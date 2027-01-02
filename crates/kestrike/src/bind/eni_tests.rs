//! ENI resolution from metadata to one network device and function on `ena`, its network state, and next hops.

use std::cell::Cell;
use std::collections::VecDeque;
use std::fs;
use std::net::Ipv4Addr;
use std::num::NonZeroU32;
use std::os::fd::AsFd;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use super::binder::{BindError, Binder, mappings_path};
use super::binder_tests::{bind_eni, new_binder, untouched, with_secondary};
use super::eni::{
    Eni, EniClass, EniClasses, EniError, IpShows, LISTING_LIMIT, NetState, Sighting, next_hop,
};
use super::eni_classes_tests::{ROOT6, ROUTES as OWN_ROUTES, set};
use super::entering_task_tests;
use super::fake_links::{self, Address};
use super::fake_neighbors::{Entry, PROXIES_OF_NO_DEVICE, READ};
use super::fake_routes::{self, Hop, READ6, Route, Rule};
use super::fixture::{
    BDF, ENI, ENI_BDF, ENI_MAC, ENS6_LOCAL, FakeKernel, FakeMetadata, Fixture, LOOPBACK_LOCAL,
    NET_DEV_HEADER, OpenWatch, VOLUME, hold_readers, make_fifo, mountinfo, neighbor_entry,
    net_dev_line, rename_listed, tmpfs_or_temp_dir,
};
use super::host::{Census, Fed, Host, Kernel, Started, SysfsKernel};
use super::metadata::body;
use super::tool::{self, Act, By, Found, Running};
use super::tool_tests::spawn_sh;
use super::unused_again_tests::{Step, send_uevents, under};

/// Every kernel file and listing the ENI's resolution and the capture of its
/// network state take as evidence is the kernel's own only where no mount
/// covers it. A mount the mount table lists at one of them shows the
/// mount's text there, which can read as a route table without a default
/// route or a counter that stands still. Each row lists a mount over one
/// entry of a host both readings otherwise accept, leaves the entry's
/// content as it is, and the reading that takes the entry refuses. The same
/// host under the mounts a stock distribution lists is accepted.
#[test]
fn a_network_entry_a_mount_covers_is_no_evidence_of_the_eni() {
    const STOCK: &str = "/dev/nvme0n1p1 / xfs rw 0 0\n\
        proc /proc proc rw 0 0\n\
        sysfs /sys sysfs rw 0 0\n\
        cgroup2 /sys/fs/cgroup cgroup2 rw 0 0\n\
        binfmt_misc /proc/sys/fs/binfmt_misc binfmt_misc rw 0 0\n\
        debugfs /sys/kernel/debug debugfs rw 0 0\n\
        configfs /sys/kernel/config configfs rw 0 0\n";
    let read = |cover: Option<&str>, resolution: bool| {
        let fixture = Fixture::new(512);
        let tail = cover.map_or(String::new(), |at| format!("tmpfs {at} tmpfs rw 0 0\n"));
        fixture.mounts(&format!("{STOCK}{tail}"));
        if resolution {
            (fixture.host)
                .resolve_eni(&FakeMetadata::new(), ENI)
                .map(drop)
        } else {
            let kernel = FakeKernel::new(&fixture.host);
            fixture.host.net_state(&kernel, "ens6").map(drop)
        }
    };
    for resolution in [true, false] {
        assert_eq!(read(None, resolution), Ok(()), "premise: a stock table");
    }
    // A link is read in its directory, so the mount that covers the
    // device's function link or the function's driver link is one over the
    // directory that holds it.
    let function = format!("/sys/bus/pci/devices/{ENI_BDF}");
    let vendor = format!("{function}/vendor");
    let resolved = [
        "/sys/class/net",
        "/sys/class/net/ens6",
        "/sys/class/net/ens6/address",
        "/sys/class/net/ens6/addr_assign_type",
        function.as_str(),
        vendor.as_str(),
        "/sys/kernel/uevent_seqnum",
        "/proc/self/net/dev",
        "/proc/self/net/route",
        "/proc/self/net/ipv6_route",
        "/proc/self/net/rt6_stats",
    ];
    let captured = [
        "/sys/kernel/uevent_seqnum",
        "/sys/class/net/ens6/master",
        "/sys/class/net/ens6/flags",
        "/sys/class/net/ens6/mtu",
        "/proc/self/net/if_inet6",
    ];
    let mut accepted = Vec::new();
    for (covers, resolution) in [(&resolved[..], true), (&captured[..], false)] {
        for cover in covers {
            if read(Some(cover), resolution).is_ok() {
                accepted.push((*cover, resolution));
            }
        }
    }
    assert_eq!(accepted, [], "entries read as the kernel's under a mount");
}

/// The configured ENI resolves to its one device and function with its metadata identity, and `resolve_eni_while` hands that device to `during`.
#[test]
fn the_configured_eni_resolves_to_its_device() {
    let fixture = Fixture::new(512);
    let eni = fixture.host.resolve_eni(&FakeMetadata::new(), ENI).unwrap();
    assert_eq!((eni.netdev.as_str(), eni.bdf.as_str()), ("ens6", ENI_BDF));
    assert_eq!(eni.mac, [0x0a, 0x11, 0x22, 0x33, 0x44, 0x55]);
    assert_eq!(
        (eni.ipv4, eni.cidr),
        (Ipv4Addr::new(10, 0, 1, 5), (Ipv4Addr::new(10, 0, 1, 0), 24))
    );
    assert_eq!((eni.device_number, eni.network_card), (1, 0));
    let (_, during, _) = fixture
        .host
        .resolve_eni_while(
            &SysfsKernel,
            &FakeMetadata::new(),
            ENI,
            None,
            |(netdev, mac)| (netdev.to_owned(), mac),
        )
        .unwrap();
    assert_eq!(
        during,
        ("ens6".to_owned(), eni.mac),
        "the work beside the field requests gets the device and the MAC the listing matched"
    );
}

#[test]
fn a_default_route_in_the_calling_thread_s_network_view_alone_refuses_the_eni() {
    const DEFAULT: &str = "Iface\tDestination\tGateway\tFlags\nens6\t00000000\t0101000A\t0003\n";
    let resolve = |thread_default: bool, leader_default: bool| {
        let fixture = Fixture::new(512);
        let proc = &fixture.host.proc;
        fs::remove_file(proc.join("thread-self")).unwrap();
        for table in ["mountinfo", "net/dev", "net/route", "net/rt6_stats"] {
            let thread = proc.join("thread-self").join(table);
            fs::create_dir_all(thread.parent().unwrap()).unwrap();
            fs::copy(proc.join("self").join(table), thread).unwrap();
        }
        fs::create_dir_all(proc.join("thread-self/ns")).unwrap();
        fs::hard_link(proc.join("self/ns/net"), proc.join("thread-self/ns/net")).unwrap();
        if thread_default {
            fixture.file("proc/thread-self/net/route", DEFAULT);
        }
        if leader_default {
            fixture.file("proc/self/net/route", DEFAULT);
        }
        fixture
            .host
            .resolve_eni(&FakeMetadata::new(), ENI)
            .map(drop)
    };
    assert_eq!(resolve(false, false), Ok(()), "premise: no default route");
    assert_eq!(
        resolve(true, false),
        Err(EniError::Management),
        "a default route in the thread's view alone"
    );
    assert_eq!(
        resolve(false, true),
        Ok(()),
        "a default route in the leader's view alone"
    );
}

/// What one resolution saw lets the next resolution of the same ENI send
/// every request at once, and it resolves the same ENI whether the listing
/// still holds or not.
#[test]
fn a_sighting_resolves_the_same_eni() {
    struct Counting(FakeMetadata, std::sync::Mutex<usize>);
    impl super::metadata::Metadata for Counting {
        fn get(&self, path: &str) -> std::io::Result<String> {
            *self.1.lock().unwrap() += 1;
            self.0.get(path)
        }
    }
    let fixture = Fixture::new(512);
    let (plain, (), seen) = fixture
        .host
        .resolve_eni_while(&SysfsKernel, &FakeMetadata::new(), ENI, None, |_| ())
        .unwrap();
    let grown = FakeMetadata::new();
    {
        let mut paths = grown.0.lock().unwrap();
        let base = "network/interfaces/macs/";
        let listing = paths.get(base).unwrap().clone();
        paths.insert(base.into(), format!("{listing}0a:77:77:77:77:77/\n"));
        paths.insert(
            format!("{base}0a:77:77:77:77:77/interface-id"),
            "eni-0bbbbbbbbbbbbbbbb".into(),
        );
    }
    // The listing, two IDs and five fields at once; a grown listing then
    // asks for its three IDs and the fields again.
    for (metadata, requests, runs) in [(FakeMetadata::new(), 8, 1), (grown, 16, 2)] {
        let counting = Counting(metadata, std::sync::Mutex::new(0));
        let ran = std::cell::Cell::new(0);
        let (again, netdev, _) = fixture
            .host
            .resolve_eni_while(&SysfsKernel, &counting, ENI, Some(&seen), |(netdev, _)| {
                ran.set(ran.get() + 1);
                netdev.to_owned()
            })
            .unwrap();
        assert_eq!((again, netdev.as_str()), (plain.clone(), "ens6"));
        assert_eq!(*counting.1.lock().unwrap(), requests);
        assert_eq!(ran.get(), runs);
    }
}

/// A sighting's early device work serves only while the same one device
/// carries the matched MAC: a device renamed while the round is out has the
/// work run again under its new name.
#[test]
fn a_sighting_reruns_the_device_work_on_a_renamed_device() {
    let fixture = Fixture::new(512);
    let (_, (), seen) = fixture
        .host
        .resolve_eni_while(&SysfsKernel, &FakeMetadata::new(), ENI, None, |_| ())
        .unwrap();
    let net = fixture.host.sys.join("class/net");
    let ran = std::cell::RefCell::new(Vec::new());
    let (eni, netdev, _) = fixture
        .host
        .resolve_eni_while(
            &SysfsKernel,
            &FakeMetadata::new(),
            ENI,
            Some(&seen),
            |(netdev, _)| {
                if ran.borrow().is_empty() {
                    fs::rename(net.join("ens6"), net.join("ens9")).unwrap();
                    rename_listed(
                        &fixture.host.proc.join("thread-self/net/dev"),
                        "ens6",
                        "ens9",
                    );
                }
                ran.borrow_mut().push(netdev.to_owned());
                netdev.to_owned()
            },
        )
        .unwrap();
    assert_eq!(*ran.borrow(), ["ens6", "ens9"]);
    assert_eq!((eni.netdev.as_str(), netdev.as_str()), ("ens9", "ens9"));
}

/// A resolution from a sighting runs the device work while its one round of
/// requests is out: the work waits for a request to arrive, and every
/// request waits for the work to start.
#[test]
fn a_sighting_overlaps_the_device_work_with_its_requests() {
    use std::sync::{Condvar, Mutex};
    use std::time::Duration;
    /// Whether a request arrived and whether the device work started.
    #[derive(Default)]
    struct Seen {
        request: bool,
        work: bool,
    }
    struct Gated(FakeMetadata, Mutex<Seen>, Condvar);
    impl Gated {
        /// Marks one side arrived and waits up to five seconds for the
        /// other, returning whether it came.
        fn meet(&self, arrive: fn(&mut Seen), other: fn(&Seen) -> bool) -> bool {
            let mut seen = self.1.lock().unwrap();
            arrive(&mut seen);
            self.2.notify_all();
            let (seen, _) = self
                .2
                .wait_timeout_while(seen, Duration::from_secs(5), |seen| !other(seen))
                .unwrap();
            other(&seen)
        }
    }
    impl super::metadata::Metadata for Gated {
        fn get(&self, path: &str) -> std::io::Result<String> {
            if !self.meet(|seen| seen.request = true, |seen| seen.work) {
                return Err(std::io::ErrorKind::TimedOut.into());
            }
            self.0.get(path)
        }
    }
    let fixture = Fixture::new(512);
    let (plain, (), seen) = fixture
        .host
        .resolve_eni_while(&SysfsKernel, &FakeMetadata::new(), ENI, None, |_| ())
        .unwrap();
    let gated = Gated(FakeMetadata::new(), Mutex::default(), Condvar::new());
    let (again, met, _) = fixture
        .host
        .resolve_eni_while(&SysfsKernel, &gated, ENI, Some(&seen), |_| {
            gated.meet(|seen| seen.work = true, |seen| seen.request)
        })
        .unwrap();
    assert_eq!(again, plain);
    assert!(met, "a request was out while the device work ran");
}

/// Each identity failure is refused with its own reason: a malformed ID, an unknown one, the primary interface, two interfaces or devices with the ENI's identity, a device off `ena`, an unsupported PCI ID, a main-table default route, and missing metadata.
#[test]
fn ambiguous_primary_or_foreign_interfaces_are_refused() {
    let resolve = |fixture: &Fixture, metadata: &FakeMetadata, id: &str| {
        fixture.host.resolve_eni(metadata, id)
    };
    let fixture = Fixture::new(512);
    let metadata = FakeMetadata::new();
    assert_eq!(resolve(&fixture, &metadata, "eni-xyz"), Err(EniError::Id));
    assert_eq!(
        resolve(&fixture, &metadata, "eni-0fff"),
        Err(EniError::NotFound)
    );
    assert_eq!(
        resolve(&fixture, &metadata, "eni-0aaaaaaaaaaaaaaaa"),
        Err(EniError::Primary)
    );

    let twice = FakeMetadata::new();
    twice.0.lock().unwrap().insert(
        "network/interfaces/macs/0a:00:00:00:00:01/interface-id".into(),
        ENI.into(),
    );
    assert_eq!(resolve(&fixture, &twice, ENI), Err(EniError::Duplicate));

    let second_card = FakeMetadata::new();
    second_card.0.lock().unwrap().insert(
        "network/interfaces/macs/0a:11:22:33:44:55/device-number".into(),
        "0".into(),
    );
    second_card.0.lock().unwrap().insert(
        "network/interfaces/macs/0a:11:22:33:44:55/network-card".into(),
        "1".into(),
    );
    assert!(
        resolve(&fixture, &second_card, ENI).is_ok(),
        "index zero on another card is not primary"
    );

    let missing = FakeMetadata::new();
    missing
        .0
        .lock()
        .unwrap()
        .remove("network/interfaces/macs/0a:11:22:33:44:55/subnet-id");
    assert!(matches!(
        resolve(&fixture, &missing, ENI),
        Err(EniError::Metadata(_))
    ));

    let duplicate = Fixture::new(512);
    duplicate.netdev("ens7", "0000:00:07.0", "0A:11:22:33:44:55", 0x1003);
    assert_eq!(
        resolve(&duplicate, &metadata, ENI),
        Err(EniError::Duplicate)
    );
    let ran = std::cell::Cell::new(false);
    assert_eq!(
        duplicate
            .host
            .resolve_eni_while(&SysfsKernel, &metadata, ENI, None, |_| ran.set(true))
            .map(drop),
        Err(EniError::Duplicate)
    );
    assert!(
        !ran.get(),
        "no device-specific work runs for an ambiguous MAC"
    );

    let unsupported = Fixture::new(512);
    unsupported.file(&format!("sys/bus/pci/devices/{ENI_BDF}/device"), "0xec21\n");
    assert!(
        resolve(&unsupported, &metadata, ENI).is_ok(),
        "both pinned IDs are supported"
    );
    unsupported.file(&format!("sys/bus/pci/devices/{ENI_BDF}/device"), "0xec22\n");
    assert_eq!(resolve(&unsupported, &metadata, ENI), Err(EniError::NotEna));

    let unbound = Fixture::new(512);
    fs::remove_file(unbound.host.pci(ENI_BDF).join("driver")).unwrap();
    assert_eq!(resolve(&unbound, &metadata, ENI), Err(EniError::NotEna));

    let managing = Fixture::new(512);
    managing.file(
        "proc/thread-self/net/route",
        "Iface\tDestination\tGateway\tFlags\nens6\t00000000\t0101000A\t0003\n",
    );
    assert_eq!(
        resolve(&managing, &metadata, ENI),
        Err(EniError::Management)
    );
    fs::remove_file(managing.root.join("proc/thread-self/net/route")).unwrap();
    assert_eq!(
        resolve(&managing, &metadata, ENI),
        Err(EniError::Unverifiable("route"))
    );
}

/// The network state reads the link flag, the addresses and the routes;
/// peers in the subnet are their own next hop, others go through the
/// subnet's router. A hop with a `REACHABLE` or `PERMANENT` entry on the
/// ENI's device needs no solicitation, and one read serves every hop; an
/// incomplete entry is removed once and its hop solicited, resolving at the
/// first poll; a hop that never answers is solicited each round and refused
/// after 5 s.
#[test]
fn network_state_and_next_hops_come_from_the_kernel() {
    let fixture = Fixture::new(512);
    let kernel = FakeKernel::new(&fixture.host);
    let state = fixture.host.net_state(&kernel, "ens6").unwrap();
    assert_eq!(
        state,
        NetState {
            mtu: NonZeroU32::new(9001).unwrap(),
            up: true,
            addresses: vec!["10.0.1.5/24 brd 10.0.1.255 metric 1003".into()],
            routes: vec!["10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003".into()],
        }
    );
    let eni = fixture.host.resolve_eni(&FakeMetadata::new(), ENI).unwrap();
    let peers = [
        Ipv4Addr::new(10, 0, 1, 9),
        Ipv4Addr::new(10, 0, 2, 7),
        Ipv4Addr::new(10, 0, 3, 8),
    ];
    let runs = kernel.runs.borrow().len();
    let hops = fixture.host.next_hops(&kernel, &eni, &peers).unwrap();
    assert_eq!(
        hops,
        [
            (peers[0], [0x0a, 0, 0, 0, 1, 9]),
            (peers[1], [0x0a, 0, 0, 0, 1, 1]),
            (peers[2], [0x0a, 0, 0, 0, 1, 1]),
        ]
    );
    assert!(
        kernel.solicits.borrow().is_empty(),
        "entries already reachable"
    );
    assert_eq!(
        kernel.runs.borrow()[runs..],
        READ,
        "one read serves every hop"
    );

    // An incomplete entry, an entry on another device only, and a permanent one.
    fixture.neighbor("ens6", &neighbor_entry("10.0.1.20", None, "INCOMPLETE"));
    fixture.neighbor(
        "ens5",
        &neighbor_entry("10.0.1.21", Some("0a:00:00:00:01:21"), "REACHABLE"),
    );
    fixture.neighbor(
        "ens6",
        &neighbor_entry("10.0.1.22", Some("0a:00:00:00:01:22"), "PERMANENT"),
    );
    kernel.answers.borrow_mut().extend([
        (Ipv4Addr::new(10, 0, 1, 20), "0a:00:00:00:01:20"),
        (Ipv4Addr::new(10, 0, 1, 21), "0a:00:00:00:01:31"),
    ]);
    let fresh = [
        Ipv4Addr::new(10, 0, 1, 20),
        Ipv4Addr::new(10, 0, 1, 21),
        Ipv4Addr::new(10, 0, 1, 22),
    ];
    let (runs, started) = (kernel.runs.borrow().len(), kernel.now());
    assert_eq!(
        fixture.host.next_hops(&kernel, &eni, &fresh).unwrap(),
        [
            (fresh[0], [0x0a, 0, 0, 0, 1, 0x20]),
            (fresh[1], [0x0a, 0, 0, 0, 1, 0x31]),
            (fresh[2], [0x0a, 0, 0, 0, 1, 0x22]),
        ]
    );
    assert_eq!(
        *kernel.solicits.borrow(),
        ["10.0.1.20 dev ens6", "10.0.1.21 dev ens6"],
        "one round solicits both unresolved hops"
    );
    assert_eq!(
        kernel.runs.borrow()[runs..],
        [
            READ[0],
            READ[1],
            "ip -4 neigh flush to 10.0.1.20 dev ens6",
            READ[0],
            READ[1],
        ],
        "the incomplete entry is removed once; the first read after the solicitations resolves"
    );
    assert_eq!(kernel.now() - started, Duration::from_millis(1));

    kernel.solicits.borrow_mut().clear();
    let unknown = Ipv4Addr::new(10, 0, 1, 77);
    let (runs, started) = (kernel.runs.borrow().len(), kernel.now());
    assert_eq!(
        fixture.host.next_hops(&kernel, &eni, &[peers[0], unknown]),
        Err(EniError::NextHop(unknown))
    );
    assert_eq!(
        *kernel.solicits.borrow(),
        ["10.0.1.77 dev ens6"; 5],
        "five rounds, none for the resolved hop"
    );
    assert_eq!(
        kernel.runs.borrow()[runs..],
        READ.repeat(21)[..],
        "one read, then four a round"
    );
    assert_eq!(kernel.now() - started, Duration::from_secs(5));

    // A listing that fails refuses the read while the table still resolves every peer.
    kernel.outputs.borrow_mut().insert(READ[1].into(), None);
    assert_eq!(
        fixture.host.next_hops(&kernel, &eni, &peers),
        Err(EniError::Unverifiable("neighbors"))
    );
    kernel.outputs.borrow_mut().remove(READ[1]);
    assert!(fixture.host.next_hops(&kernel, &eni, &peers).is_ok());
    fixture.neighbor(
        "ens6",
        &neighbor_entry("10.0.1.x", Some("0a:00:00:00:01:09"), "REACHABLE"),
    );
    assert_eq!(
        fixture.host.next_hops(&kernel, &eni, &peers),
        Err(EniError::Unverifiable("neighbors"))
    );

    // `next_hops` returns `Unverifiable("neighbors")` before solicitation
    // because `batch` rejects `#` in the device name.
    let split = super::eni::Eni {
        netdev: "ens6#".into(),
        ..eni.clone()
    };
    fixture.neighbor(
        "ens6#",
        &neighbor_entry("10.0.1.9", Some("0a:00:00:00:01:09"), "REACHABLE"),
    );
    kernel.solicits.borrow_mut().clear();
    assert_eq!(
        fixture.host.next_hops(&kernel, &split, &peers[..1]),
        Err(EniError::Unverifiable("neighbors"))
    );
    assert!(kernel.solicits.borrow().is_empty());
    assert_eq!(
        next_hop(
            (Ipv4Addr::new(10, 0, 1, 0), 24),
            Ipv4Addr::new(10, 0, 1, 255)
        ),
        Ipv4Addr::new(10, 0, 1, 255)
    );
    assert_eq!(
        next_hop((Ipv4Addr::new(10, 0, 0, 0), 16), Ipv4Addr::new(10, 1, 0, 1)),
        Ipv4Addr::new(10, 0, 0, 1)
    );
}

/// A metadata response yields its body for 200, `NotFound` for 404, and refuses anything else.
#[test]
fn metadata_responses_yield_only_successful_bodies() {
    assert_eq!(
        body("HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nabc".to_owned()).unwrap(),
        "abc"
    );
    assert_eq!(
        body("HTTP/1.1 404 Not Found\r\n\r\n".to_owned())
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::NotFound
    );
    assert_eq!(
        body("HTTP/1.1 401 Unauthorized\r\n\r\n".to_owned())
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::InvalidData
    );
    assert_eq!(
        body("garbage".to_owned()).unwrap_err().kind(),
        std::io::ErrorKind::InvalidData
    );
}

#[test]
fn addresses_keep_the_attributes_of_their_prefix_route() {
    let fixture = Fixture::new(512);
    let kernel = FakeKernel::new(&fixture.host);
    let script = |addresses: &[Address]| {
        fake_links::script_addresses(&kernel, &fake_links::ens6(), addresses);
    };
    script(&[
        inet("10.0.1.5", 24)
            .metric(1003)
            .broadcast("10.0.1.255")
            .flag("dynamic")
            .flag("noprefixroute")
            .lifetimes(3000, 3000),
        inet("10.0.1.6", 24)
            .broadcast("10.0.1.255")
            .flag("secondary"),
    ]);
    assert_eq!(
        fixture.host.net_state(&kernel, "ens6").unwrap().addresses,
        [
            "10.0.1.5/24 brd 10.0.1.255 metric 1003 noprefixroute",
            "10.0.1.6/24 brd 10.0.1.255"
        ]
    );
    script(&[inet("10.0.1.5", 24).with(",\"metric\":\"dev\"")]);
    assert_eq!(
        fixture.host.net_state(&kernel, "ens6"),
        Err(EniError::Unverifiable("addresses"))
    );
}

/// Resolution drops kernel-derived route flags and rejects multipath routes, route words or device names incompatible with release's `ip -batch`, malformed listed MACs, and ENIs bound to `vfio-pci`.
#[test]
fn routes_listings_and_drivers_fail_closed() {
    let fixture = Fixture::new(512);
    let kernel = FakeKernel::new(&fixture.host);
    kernel.outputs.borrow_mut().insert(
        "ip -4 -o route show table all dev ens6".into(),
        Some("10.0.1.0/24 proto kernel scope link src 10.0.1.5 linkdown\n".into()),
    );
    assert_eq!(
        fixture.host.net_state(&kernel, "ens6").unwrap().routes,
        ["10.0.1.0/24 proto kernel scope link src 10.0.1.5"]
    );
    kernel.outputs.borrow_mut().insert(
        "ip -4 -o route show table all dev ens6".into(),
        Some("10.9.0.0/16 proto static\n\tnexthop via 10.0.1.1 dev ens6 weight 1\n".into()),
    );
    assert_eq!(
        fixture.host.net_state(&kernel, "ens6"),
        Err(EniError::Unverifiable("routes"))
    );
    // Release replays the state through `ip -batch`, where `#` starts a comment.
    kernel.outputs.borrow_mut().insert(
        "ip -4 -o route show table all dev ens6".into(),
        Some("10.0.1.0/24 proto my#proto scope link\n".into()),
    );
    assert_eq!(
        fixture.host.net_state(&kernel, "ens6"),
        Err(EniError::Unverifiable("routes"))
    );
    fixture.file("sys/class/net/ens#6/flags", "0x1003\n");
    // The missing sysfs MTU takes precedence over the `ip -batch`
    // restriction on `#` in interface names.
    assert_eq!(
        fixture.host.net_state(&kernel, "ens#6"),
        Err(EniError::Unverifiable("mtu"))
    );
    fixture.file("sys/class/net/ens#6/mtu", "9001\n");
    assert_eq!(
        fixture.host.net_state(&kernel, "ens#6"),
        Err(EniError::Unverifiable("ip"))
    );

    let metadata = FakeMetadata::new();
    metadata.0.lock().unwrap().insert(
        "network/interfaces/macs/".into(),
        "0a:00:00:00:00:01/\n../../../latest/api/\n".into(),
    );
    assert_eq!(
        fixture.host.resolve_eni(&metadata, ENI),
        Err(EniError::Attribute("mac"))
    );

    fs::remove_file(fixture.host.pci(ENI_BDF).join("driver")).unwrap();
    fs::create_dir_all(fixture.host.sys.join("bus/pci/drivers/vfio-pci")).unwrap();
    std::os::unix::fs::symlink(
        fixture.host.sys.join("bus/pci/drivers/vfio-pci"),
        fixture.host.pci(ENI_BDF).join("driver"),
    )
    .unwrap();
    assert_eq!(
        fixture.host.resolve_eni(&FakeMetadata::new(), ENI),
        Err(EniError::NotEna)
    );
}

/// A default route through a device whose name is the ENI's name and a
/// space outside ASCII is no default route of the ENI. The kernel parts
/// the fields of its two route tables with ASCII white space, so the name
/// stands whole in its line: the ENI resolves beside such a route in the
/// IPv4 table and in the IPv6 table, and each table refuses the ENI as
/// the host's management interface where its line names the ENI itself.
/// A read that cut a line at every white space takes either route as the
/// ENI's and refuses a device that carries none.
#[test]
fn a_default_route_of_a_device_named_with_a_space_outside_ascii_is_not_the_eni_s() {
    let metadata = FakeMetadata::new();
    let zeros = "0".repeat(32);
    let tables = |name: &str| {
        [
            (
                "proc/thread-self/net/route",
                format!("Iface\tDestination\tGateway\tFlags\n{name}\t00000000\t0101000A\t0003\n"),
            ),
            (
                "proc/thread-self/net/ipv6_route",
                format!(
                    "{zeros} 00 {zeros} 00 {zeros} 00000400 00000001 00000000 00000003 {name}\n"
                ),
            ),
        ]
    };
    let mut seen = Vec::new();
    for ((path, other), (_, own)) in tables("ens6\u{2003}").into_iter().zip(tables("ens6")) {
        let fixture = Fixture::new(512);
        fixture.file(path, &other);
        let beside = fixture.host.resolve_eni(&metadata, ENI).map(drop);
        fixture.file(path, &own);
        let through = fixture.host.resolve_eni(&metadata, ENI).map(drop);
        seen.push((beside, through));
    }
    assert_eq!(
        seen,
        [
            (Ok(()), Err(EniError::Management)),
            (Ok(()), Err(EniError::Management))
        ],
        "(beside the other device's default route, with the ENI's own) in the IPv4 table and in \
         the IPv6 table"
    );
}

/// A MAC the host assigned, an IPv6 default route through the device, and
/// any IPv6 address beyond one link-local address, which lie outside what
/// release restores, all refuse.
#[test]
fn assigned_macs_and_ipv6_state_refuse() {
    let fixture = Fixture::new(512);
    let metadata = FakeMetadata::new();
    fixture.file("sys/class/net/ens6/addr_assign_type", "3\n");
    assert_eq!(
        fixture.host.resolve_eni(&metadata, ENI),
        Err(EniError::Attribute("addr_assign_type"))
    );
    fixture.file("sys/class/net/ens6/addr_assign_type", "0\n");
    fixture.file(
        "proc/thread-self/net/ipv6_route",
        &format!(
            "{} 00 {} 00 {} 00000400 00000001 00000000 00000003     ens6\n",
            "0".repeat(32),
            "0".repeat(32),
            "0".repeat(32)
        ),
    );
    assert_eq!(
        fixture.host.resolve_eni(&metadata, ENI),
        Err(EniError::Management)
    );
    fs::remove_file(fixture.root.join("proc/thread-self/net/ipv6_route")).unwrap();
    assert!(
        fixture.host.resolve_eni(&metadata, ENI).is_ok(),
        "a host without IPv6 has no table"
    );
    let kernel = FakeKernel::new(&fixture.host);
    let local = "fe800000000000000000000000000005 03 40 20 80     ens6\n\
                 00000000000000000000000000000001 01 80 10 80       lo\n\
                 26001f18000000000000000000000004 02 80 00 80     ens5\n";
    fixture.file("proc/thread-self/net/if_inet6", local);
    assert!(
        fixture.host.net_state(&kernel, "ens6").is_ok(),
        "one link-local address and other devices' addresses pass"
    );
    for extra in [
        "26001f18000000000000000000000005 03 80 00 80     ens6",
        "fec00000000000000000000000000005 03 40 40 80     ens6",
        "fe800000000000000000000000000006 03 40 20 80     ens6",
    ] {
        fixture.file(
            "proc/thread-self/net/if_inet6",
            &format!("{local}{extra}\n"),
        );
        assert_eq!(
            fixture.host.net_state(&kernel, "ens6"),
            Err(EniError::Unverifiable("ipv6")),
            "{extra}"
        );
    }
    fixture.file("proc/thread-self/net/if_inet6", "26001f18 03 80 00 ens6\n");
    assert_eq!(
        fixture.host.net_state(&kernel, "ens6"),
        Err(EniError::Unverifiable("addresses"))
    );
    fs::remove_file(fixture.root.join("proc/thread-self/net/if_inet6")).unwrap();
    fs::create_dir(fixture.root.join("proc/thread-self/net/if_inet6")).unwrap();
    assert_eq!(
        fixture.host.net_state(&kernel, "ens6"),
        Err(EniError::Unverifiable("addresses"))
    );
}

/// The capture keeps a supported address's represented words, drops the
/// derived flags and lifetimes, and refuses each member of an address outside the
/// restoration domain with the detail that names it.
#[test]
fn the_capture_refuses_each_unrepresented_address_word() {
    let fixture = Fixture::new(512);
    let kernel = FakeKernel::new(&fixture.host);
    let set = |address: Address| {
        fake_links::script_addresses(&kernel, &fake_links::ens6(), &[address]);
    };
    set(inet("10.0.1.5", 24)
        .metric(1003)
        .broadcast("10.0.1.255")
        .flag("secondary")
        .flag("dynamic")
        .flag("noprefixroute")
        .lifetimes(3000, 2000));
    assert_eq!(
        fixture.host.net_state(&kernel, "ens6").unwrap().addresses,
        ["10.0.1.5/24 brd 10.0.1.255 metric 1003 noprefixroute"]
    );
    let plain = || inet("10.0.1.5", 24);
    let refused = [
        (plain().scope("253"), "scope"),
        (plain().scope("254"), "scope"),
        (plain().scope("global"), "scope"),
        (plain().label("ens6:x"), "label"),
        (plain().unlabeled(), "label"),
        (inet("10.0.1.5", 32).peer("10.0.1.6"), "peer"),
        (plain().flag("deprecated").flag("dynamic"), "deprecated"),
        (plain().flag("tentative"), "addresses"),
        (plain().flag("home"), "addresses"),
        (plain().label("ens6 eth0"), "label"),
        (plain().label("ens6x"), "label"),
        (plain().label("foo"), "label"),
        (inet("10.0.1.5", 33), "addresses"),
        (inet("ten.0.1.5", 24), "addresses"),
        (inet("10.0.1.5", 33).flag("deprecated"), "addresses"),
    ];
    for (address, detail) in refused {
        let words = format!("{address:?}");
        set(address);
        assert_eq!(
            fixture.host.net_state(&kernel, "ens6"),
            Err(EniError::Unverifiable(detail)),
            "{words}"
        );
    }
}

/// The capture keeps main-table routes, drops the local table's kernel
/// entries of the device's addresses, and refuses a route in any other table
/// and an `ip rule` naming the device or one of its addresses, while the
/// default rules and a rule on another address pass.
#[test]
fn the_capture_refuses_other_tables_and_rules_naming_the_eni() {
    let fixture = Fixture::new(512);
    let kernel = FakeKernel::new(&fixture.host);
    let (routes, rules) = (
        "ip -4 -o route show table all dev ens6".to_owned(),
        "ip -4 -o rule show".to_owned(),
    );
    let main =
        "10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003\n10.9.0.0/16 via 10.0.1.1\n";
    let derived = "local 10.0.1.5 table local proto kernel scope host src 10.0.1.5\n\
                   broadcast 10.0.1.255 table local proto kernel scope link src 10.0.1.5\n";
    let defaults = "0:\tfrom all lookup local\n32766:\tfrom all lookup main\n32767:\tfrom all lookup default\n";
    let mut outputs = kernel.outputs.borrow_mut();
    outputs.insert(routes.clone(), Some(format!("{main}{derived}")));
    outputs.insert(
        rules.clone(),
        Some(format!("{defaults}32765:\tfrom 10.0.2.5 lookup 7\n")),
    );
    drop(outputs);
    assert_eq!(
        fixture.host.net_state(&kernel, "ens6").unwrap().routes,
        [
            "10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003",
            "10.9.0.0/16 via 10.0.1.1"
        ]
    );
    for route in [
        "10.8.0.0/16 via 10.0.1.1 table 7",
        "local 10.0.1.9 table local proto kernel scope host src 10.0.1.5",
        "broadcast 10.0.1.127 table local proto kernel scope link src 10.0.1.5",
        "broadcast 10.0.1.0 table local proto kernel scope link src 10.0.1.5",
        "local 10.0.1.9 table local proto static scope host",
        "local 10.0.1.5 table local proto static scope host src 10.0.1.5",
        "10.5.0.0/16 nhid 5 via 10.0.1.1",
        "10.5.0.0/16 nhid 5 via 10.0.1.1 proto static",
        "10.8.0.0/16 via 10.0.1.1 table local proto kernel",
    ] {
        kernel
            .outputs
            .borrow_mut()
            .insert(routes.clone(), Some(format!("{main}{route}\n")));
        assert_eq!(
            fixture.host.net_state(&kernel, "ens6"),
            Err(EniError::Unverifiable("routes")),
            "{route}"
        );
    }
    kernel
        .outputs
        .borrow_mut()
        .insert(routes, Some(main.into()));
    for rule in [
        "32765:\tfrom 10.0.1.5 lookup 7",
        "32765:\tfrom all to 10.0.1.5/32 lookup 7",
        "32765:\tfrom all iif ens6 lookup 7",
        "32765:\tnot from all oif ens6 lookup 7",
    ] {
        kernel
            .outputs
            .borrow_mut()
            .insert(rules.clone(), Some(format!("{defaults}{rule}\n")));
        assert_eq!(
            fixture.host.net_state(&kernel, "ens6"),
            Err(EniError::Unverifiable("rules")),
            "{rule}"
        );
    }
}

/// The capture admits the kernel's own IPv6 entries of the device's one
/// link-local address, and refuses any other IPv6 route of the device, an
/// IPv6 rule naming it, a rule of either family naming one of its altnames,
/// and an address listing of another device. An altname spelled as the
/// route flag `dead` or `linkdown` names the device like any other: a rule
/// that selects by it names the device, in the member of an IPv6 rule as
/// in the word of an IPv4 rule's line.
#[test]
fn the_capture_admits_only_derived_ipv6_entries_and_refuses_rules_by_any_name() {
    const ADDRESS: &str = "fe80::811:22ff:fe33:4455";
    let fixture = Fixture::new(512);
    let kernel = FakeKernel::new(&fixture.host);
    fixture.file(
        "proc/thread-self/net/if_inet6",
        "fe80000000000000081122fffe334455 03 40 20 80     ens6\n",
    );
    let rules = "ip -4 -o rule show".to_owned();
    let derived = || {
        vec![
            Route::link_local("ens6"),
            Route::local(ADDRESS, "ens6"),
            Route::multicast("ens6"),
        ]
    };
    let set = |command: &String, output: String| {
        kernel
            .outputs
            .borrow_mut()
            .insert(command.clone(), Some(output));
    };
    let named = fake_links::ens6()
        .altname("enp0s6")
        .altname("dead")
        .altname("linkdown");
    fake_links::script_addresses(&kernel, &named, &[fake_links::ens6_address()]);
    kernel.routes6.replace(derived());
    assert!(fixture.host.net_state(&kernel, "ens6").is_ok());
    let multipath = Route::to("fe80::/64")
        .protocol(2)
        .metric(256)
        .hop(Hop::on("ens6").via("fe80::1"))
        .hop(Hop::on("ens6").via("fe80::2"));
    for route in [
        Route::to("2001:db8::/64").dev("ens6").table(7),
        Route::to("2001:db8:1::/64").dev("ens6").protocol(4),
        Route::local("fe80::5", "ens6"),
        Route::local("fe80::", "ens6").kind(4),
        Route::link_local("ens6").protocol(4),
        Route::link_local("ens6").table(7),
        Route::multicast("ens6").table(7),
        Route::link_local("ens6").via("fe80::1").metric(1024),
        Route::link_local("ens6").metric(1024),
        multipath,
        Route::local(ADDRESS, "ens6").metric(1024),
        Route::multicast("ens6").metric(1024),
        Route::to("2001:db8::").dev("ens6"),
        Route::to("2001:db8::/64").ahead(",\"nhid\":6").dev("ens6"),
        Route::to("2001:db8:1::").dev("ens6").table(7),
    ] {
        let listed: Vec<Route> = derived().into_iter().chain([route.clone()]).collect();
        kernel.routes6.replace(listed);
        assert_eq!(
            fixture.host.net_state(&kernel, "ens6"),
            Err(EniError::Unverifiable("routes")),
            "{route:?}"
        );
    }
    kernel.routes6.replace(derived());
    let rule = || Rule::lookup(32765, 7);
    for rule6 in [
        rule().iif("ens6"),
        rule().oif("enp0s6"),
        rule().iif("dead"),
        rule().not().oif("linkdown"),
        rule().from(ADDRESS, None),
        rule().to(ADDRESS, None),
    ] {
        let listed: Vec<Rule> = (fake_routes::host_rules().into_iter())
            .chain([rule6.clone()])
            .collect();
        kernel.rules6.replace(listed);
        assert_eq!(
            fixture.host.net_state(&kernel, "ens6"),
            Err(EniError::Unverifiable("rules")),
            "{rule6:?}"
        );
    }
    kernel.rules6.replace(fake_routes::host_rules());
    for rule4 in [
        "32765:\tfrom all iif enp0s6 lookup 7",
        "32765:\tfrom all iif dead lookup 7",
        "32765:\tfrom all oif linkdown lookup 7",
    ] {
        set(&rules, format!("0:\tfrom all lookup local\n{rule4}\n"));
        assert_eq!(
            fixture.host.net_state(&kernel, "ens6"),
            Err(EniError::Unverifiable("rules")),
            "{rule4}"
        );
        set(&rules, String::new());
    }
    // The kernel's `fe80::/64` belongs to a link-local address the device holds.
    fixture.file(
        "proc/thread-self/net/if_inet6",
        "fe80000000000000081122fffe334466 03 40 20 80     ens5\n",
    );
    kernel
        .routes6
        .replace(vec![Route::link_local("ens6"), Route::local("::1", "lo")]);
    assert_eq!(
        fixture.host.net_state(&kernel, "ens6"),
        Err(EniError::Unverifiable("routes"))
    );
    set(
        &fake_links::address_listing("ens6"),
        fake_links::addressed(
            &fake_links::Link::ether(4, "ens7", ENI_MAC),
            &[fake_links::ens6_address()],
        ),
    );
    assert_eq!(
        fixture.host.net_state(&kernel, "ens6"),
        Err(EniError::Unverifiable("ip"))
    );
}

/// The capture admits a link-local address with any interface identifier
/// and treats the IPv4 prefix route, the IPv4 local-table entries,
/// `fe80::/64` and the link-local `local` entry as optional. It drops the
/// kernel-derived local-table and IPv6 entries and keeps the IPv4 prefix
/// route the kernel prints.
#[test]
fn the_capture_admits_a_hand_assigned_link_local_address_and_absent_derived_entries() {
    let fixture = Fixture::new(512);
    let kernel = FakeKernel::new(&fixture.host);
    let set = |command: &str, output: &str| {
        kernel
            .outputs
            .borrow_mut()
            .insert(command.to_owned(), Some(output.to_owned()));
    };
    let routes = "ip -4 -o route show table all dev ens6";
    let own6 = |address: &str| {
        vec![
            Route::link_local("ens6"),
            Route::local(address, "ens6"),
            Route::multicast("ens6"),
        ]
    };
    fake_links::script_addresses(
        &kernel,
        &fake_links::ens6(),
        &[inet("10.0.1.5", 24).broadcast("10.0.1.255")],
    );
    set(
        routes,
        "10.0.1.0/24 proto kernel scope link src 10.0.1.5\n\
         10.9.0.0/16 via 10.0.1.1\n\
         local 10.0.1.5 table local proto kernel scope host src 10.0.1.5\n\
         broadcast 10.0.1.255 table local proto kernel scope link src 10.0.1.5\n",
    );
    fixture.file(
        "proc/thread-self/net/if_inet6",
        "fe80000000000000081122fffe334455 03 40 20 80     ens6\n",
    );
    kernel.routes6.replace(own6("fe80::811:22ff:fe33:4455"));
    let generated = fixture.host.net_state(&kernel, "ens6").unwrap();
    assert_eq!(generated.addresses, ["10.0.1.5/24 brd 10.0.1.255"]);
    assert_eq!(
        generated.routes,
        [
            "10.0.1.0/24 proto kernel scope link src 10.0.1.5",
            "10.9.0.0/16 via 10.0.1.1"
        ]
    );
    fixture.file(
        "proc/thread-self/net/if_inet6",
        "fe800000000000000000000000000005 03 40 20 80     ens6\n",
    );
    kernel.routes6.replace(own6("fe80::5"));
    assert_eq!(fixture.host.net_state(&kernel, "ens6").unwrap(), generated);
    set(routes, "10.9.0.0/16 via 10.0.1.1\n");
    kernel.routes6.replace(vec![Route::multicast("ens6")]);
    let absent = fixture.host.net_state(&kernel, "ens6").unwrap();
    assert_eq!(absent.addresses, generated.addresses);
    assert_eq!(absent.routes, ["10.9.0.0/16 via 10.0.1.1"]);
}

/// The complete IPv6 listing holds what a listing by device leaves out
/// under `ip` before 6.10: a multipath route with a next hop on the
/// device, and a route through a nexthop object that names no device.
/// Each refuses the capture, since the bind removes it and release
/// replays no IPv6 route. The routes of other devices beside the device's
/// own entries leave the capture unchanged.
#[test]
fn an_ipv6_route_of_the_device_listed_only_in_the_complete_listing_refuses_the_capture() {
    let fixture = Fixture::new(512);
    let kernel = FakeKernel::new(&fixture.host);
    fixture.file(
        "proc/thread-self/net/if_inet6",
        "fe80000000000000081122fffe334455 03 40 20 80     ens6\n",
    );
    let alone = fixture.host.net_state(&kernel, "ens6").unwrap();
    let object = ",\"nhid\":6";
    kernel.routes6.replace(vec![
        Route::link_local("ens6"),
        Route::local("fe80::811:22ff:fe33:4455", "ens6"),
        Route::link_local("d1"),
        Route::local("::1", "lo"),
        Route::to("2001:db8:2::/64")
            .ahead(object)
            .via("fe80::1")
            .dev("d1"),
        Route::to("2001:db8:1::/64")
            .hop(Hop::on("d1").via("fe80::1"))
            .hop(Hop::on("d2").via("fe80::2")),
    ]);
    assert_eq!(fixture.host.net_state(&kernel, "ens6").unwrap(), alone);
    for route in [
        Route::to("2001:db8:1::/64")
            .hop(Hop::on("d1").via("fe80::1"))
            .hop(Hop::on("ens6").via("fe80::2")),
        Route::to("2001:db8:2::/64").ahead(object),
    ] {
        kernel
            .routes6
            .replace(vec![Route::local("::1", "lo"), route.clone()]);
        assert_eq!(
            fixture.host.net_state(&kernel, "ens6"),
            Err(EniError::Unverifiable("routes")),
            "{route:?}"
        );
    }
}

/// The capture reads the complete IPv6 listing through the route row,
/// which holds a `seg6local` encapsulation as the object `encap`: the
/// table behind `vrftable` is a member of that object, under `-N` its
/// number, and no member of the route. A route of another device with
/// such an encapsulation keeps its device and leaves the capture
/// unchanged, and a next hop on the device with one refuses it.
#[test]
fn an_ipv6_seg6local_route_keeps_its_device_behind_a_table_named_as_a_word() {
    let fixture = Fixture::new(512);
    let kernel = FakeKernel::new(&fixture.host);
    fixture.file(
        "proc/thread-self/net/if_inet6",
        "fe80000000000000081122fffe334455 03 40 20 80     ens6\n",
    );
    let set = |routes: Vec<Route>| {
        let listed = [Route::local("::1", "lo")].into_iter().chain(routes);
        kernel.routes6.replace(listed.collect());
    };
    let block = |table: u32| {
        format!(
            "\"encap\":{{\"encap_type\":\"seg6local\",\"action\":\"End.DT4\",\"vrftable\":\"{table}\"}}"
        )
    };
    let alone = fixture.host.net_state(&kernel, "ens6").unwrap();
    set(vec![
        Route::to("2001:db8:3::/64")
            .ahead(&format!(",{}", block(100)))
            .dev("vrf100"),
        Route::to("2001:db8:4::/64")
            .ahead(&format!(",{}", block(254)))
            .dev("other0"),
    ]);
    assert_eq!(fixture.host.net_state(&kernel, "ens6"), Ok(alone));
    set(vec![
        Route::to("2001:db8:5::/64")
            .hop(Hop::on("ens6").ahead(&format!("{},", block(7))))
            .hop(Hop::on("d1").via("fe80::1")),
    ]);
    assert_eq!(
        fixture.host.net_state(&kernel, "ens6"),
        Err(EniError::Unverifiable("routes"))
    );
}

/// The kernel takes a backslash in an alternative name, and the capture
/// takes each alternative name whole from the listing's `altnames`. A rule
/// that names `eni0\` names the device that holds that alternative name,
/// as the first of its names or the last, and refuses the capture with
/// `rules`; a rule that names `eni0` names another device there, and the
/// state is captured. The controls hold the plain name `eni0` in each
/// place, where the rule that names it refuses.
#[test]
fn the_capture_takes_an_altname_that_ends_in_a_backslash_of_its_own_whole() {
    let fixture = Fixture::new(512);
    let kernel = FakeKernel::new(&fixture.host);
    fixture.file(
        "proc/thread-self/net/if_inet6",
        "fe80000000000000081122fffe334455 03 40 20 80     ens6\n",
    );
    let alone = fixture.host.net_state(&kernel, "ens6").unwrap();
    let captured = |altnames: &[&str], named: &str| {
        let link = (altnames.iter()).fold(fake_links::ens6(), |link, name| link.altname(name));
        fake_links::script_addresses(&kernel, &link, &[fake_links::ens6_address()]);
        let listed =
            (fake_routes::host_rules().into_iter()).chain([Rule::lookup(32765, 7).iif(named)]);
        kernel.rules6.replace(listed.collect());
        fixture.host.net_state(&kernel, "ens6")
    };
    let refused = Err(EniError::Unverifiable("rules"));
    let (middle, last): (&[&str], &[&str]) = (&["eni0\\", "enp0s6"], &["enp0s6", "eni0\\"]);
    assert_eq!(
        [
            captured(middle, "eni0\\"),
            captured(last, "eni0\\"),
            captured(middle, "eni0"),
            captured(last, "eni0"),
            captured(&["eni0", "enp0s6"], "eni0"),
            captured(&["enp0s6", "eni0"], "eni0"),
        ],
        [
            refused.clone(),
            refused.clone(),
            Ok(alone.clone()),
            Ok(alone),
            refused.clone(),
            refused,
        ],
        "(a rule that names the whole name, first among the names and last; a rule \
         that names the name without its backslash, in the two places; the plain name in the two \
         places, named by a rule)"
    );
}

/// A rule whose device no link holds, and which the kernel does not mark
/// as detached, refuses the capture with `rules`. The kernel resolves the
/// name a rule selects by to a device's index once and matches by that
/// index from then on. Where the rule is attached to no device by a
/// selector, it marks that selector as detached, which the tool prints as
/// the member `iif_detached` or `oif_detached` behind the name. The mark
/// says nothing of the name: a rule made by an alternative name of
/// the ENI still selects the ENI once that name is taken off the
/// device, prints with no mark, and names a device of no listing: the
/// capture cannot tell whose the name was, the bind would detach the rule,
/// and no release attaches it again.
///
/// The first two rows hold such a rule, by `iif` and by `oif`. A capture
/// that compared a rule's device with the ENI's names alone would pass
/// both. The controls: the same two rules with the kernel's mark, which
/// select no device; a rule whose device another link of the listing
/// holds by its name; and one that names the fixture's other device. The
/// mark counts where it holds `null` or `true`: a rule whose mark holds
/// `false`, a number or a string is outside its row and refuses with
/// `rules`, where a reader of the mark's presence alone would take the
/// rule for a detached one and return the record. It refuses so also
/// where a link holds its name, where a reader that took such a value
/// for no mark would find the name held and return the record.
#[test]
fn an_ipv6_rule_that_is_attached_to_a_name_no_link_holds_refuses_the_capture() {
    let fixture = Fixture::new(512);
    let kernel = FakeKernel::new(&fixture.host);
    fixture.file(
        "proc/thread-self/net/if_inet6",
        "fe80000000000000081122fffe334455 03 40 20 80     ens6\n",
    );
    let alone = fixture.host.net_state(&kernel, "ens6").unwrap();
    let captured = |rule: Rule| {
        let listed = fake_routes::host_rules().into_iter().chain([rule]);
        kernel.rules6.replace(listed.collect());
        fixture.host.net_state(&kernel, "ens6")
    };
    let rule = || Rule::lookup(32765, 7);
    let refused = Err(EniError::Unverifiable("rules"));
    // The mark is a member that holds `null`, as the tool prints it, or `true`. A rule whose mark
    // holds another value stands outside its row of the form.
    assert_eq!(
        ["true", "false", "0", "\"\""].map(|mark| captured(rule().iif("uplink0").marked(mark))),
        [
            Ok(alone.clone()),
            refused.clone(),
            refused.clone(),
            refused.clone()
        ],
        "a rule whose mark of a detached device holds `true`, `false`, a number and a string"
    );
    // Such a rule is outside its row whoever holds its name: here the fixture's other device does.
    assert_eq!(
        captured(rule().oif("ens5").marked("false")),
        refused.clone(),
        "a rule whose name a link holds and whose mark of a detached device holds `false`"
    );
    assert_eq!(
        [
            captured(rule().iif("uplink0").left()),
            captured(rule().oif("uplink0").left()),
            captured(rule().iif("uplink0").detached()),
            captured(rule().oif("uplink0").detached()),
            captured(rule().iif("uplink0")),
            captured(rule().oif("ens5")),
        ],
        [
            refused.clone(),
            refused,
            Ok(alone.clone()),
            Ok(alone.clone()),
            Ok(alone.clone()),
            Ok(alone),
        ],
        "(a rule attached to a name no link holds, by `iif` and by `oif`; the two with the \
         kernel's mark of a detached device; a rule whose name another link holds; a rule that \
         names the fixture's other device)"
    );
}

/// A string of the listing holds its text whole, a space outside ASCII
/// among it, so a name with such a space stands in its one member and
/// takes no word of its route. Here a program named `blue`, a no-break
/// space and `metric` stands in the encapsulation of a next hop: the
/// hop's device is its member `dev` whatever the name spells, so the
/// route with that hop on the device refuses the capture, under the em
/// space, U+2003, as under the no-break space, and the route with it on
/// another device leaves the capture unchanged, as the control does, the
/// route with a program of an ASCII name. The device's main-table entry
/// whose preference holds a no-break space behind `medium` is none of
/// the kernel's own entries and refuses the capture.
#[test]
fn an_ipv6_route_line_with_a_space_outside_ascii_whitespace_refuses_the_capture() {
    let fixture = Fixture::new(512);
    let kernel = FakeKernel::new(&fixture.host);
    fixture.file(
        "proc/thread-self/net/if_inet6",
        "fe80000000000000081122fffe334455 03 40 20 80     ens6\n",
    );
    let captured = |route: Route| {
        (kernel.routes6).replace(vec![Route::local("::1", "lo"), route]);
        fixture.host.net_state(&kernel, "ens6")
    };
    let multipath = |name: &str, device: &str| {
        let block = format!(
            "\"encap\":{{\"encap_type\":\"seg6local\",\"action\":\"End.BPF\",\"endpoint\":\"{name}\"}},"
        );
        Route::to("2001:db8:5::/64")
            .hop(Hop::on(device).ahead(&block))
            .hop(Hop::on("d1").via("fe80::1"))
    };
    let alone = fixture.host.net_state(&kernel, "ens6").unwrap();
    let refused = Err(EniError::Unverifiable("routes"));
    assert_eq!(
        [
            captured(multipath("blue_metric", "d2")),
            captured(multipath("blue\u{a0}metric", "ens6")),
            captured(multipath("blue\u{a0}metric", "d2")),
            captured(multipath("blue\u{2003}metric", "ens6")),
        ],
        [
            Ok(alone.clone()),
            refused.clone(),
            Ok(alone),
            refused.clone()
        ],
        "(an ASCII name, the no-break space in the name of a next hop on the device, in one on \
         another device, the em space in the name of a next hop on the device)"
    );
    let own = fake_routes::json(&[Route::local("::1", "lo"), Route::link_local("ens6")]);
    let spaced = own.replace(
        "\"metric\":256,\"flags\":[],\"pref\":\"medium\"",
        "\"metric\":256,\"flags\":[],\"pref\":\"medium\u{a0}\"",
    );
    assert_ne!(spaced, own, "premise: the device's entry holds the space");
    set(&kernel, READ6[1], Some(spaced));
    assert_eq!(fixture.host.net_state(&kernel, "ens6"), refused);
    set(&kernel, READ6[1], Some(own));
    assert!(fixture.host.net_state(&kernel, "ens6").is_ok());
}

/// A program's annotation is one string inside the object `encap`, as
/// iproute2 prints an encapsulation from 6.3.0 on, and takes no word of
/// its route. A multipath route whose next hop on the device holds the
/// annotation `audit out dev d2` refuses the capture, by that hop's own
/// `dev`. A route of another device with an annotation and one next hop,
/// a route of a device-less type with one, which the kernel lists under
/// the loopback device, and the route of another device with a tunnel
/// encapsulation that names no program each leave the capture unchanged.
/// In the form of iproute2 6.2.0, where `encap` is a string and the
/// program's name stands among the route's own members, the annotated
/// route of another device refuses the capture.
#[test]
fn an_ipv6_multipath_route_with_a_program_s_annotation_refuses_the_capture() {
    let fixture = Fixture::new(512);
    let kernel = FakeKernel::new(&fixture.host);
    fixture.file(
        "proc/thread-self/net/if_inet6",
        "fe80000000000000081122fffe334455 03 40 20 80     ens6\n",
    );
    let captured = |route: Route| {
        (kernel.routes6).replace(vec![Route::local("::1", "lo"), route]);
        fixture.host.net_state(&kernel, "ens6")
    };
    let program = |name: &str| format!("\"encap\":{{\"encap_type\":\"bpf\",\"in\":\"{name}\"}}");
    let alone = fixture.host.net_state(&kernel, "ens6").unwrap();
    let tunnel = ",\"encap\":{\"encap_type\":\"mpls\",\"dst\":\"100\"}";
    let annotated = Route::to("2001:db8:6::/64")
        .ahead(&format!(",{}", program("audit out")))
        .via("fe80::1")
        .dev("d1");
    for unchanged in [
        Route::to("2001:db8:6::/64")
            .ahead(tunnel)
            .via("fe80::1")
            .dev("d1"),
        annotated.clone(),
        Route::to("2001:db8:8::/64")
            .kind(6)
            .ahead(&format!(",{}", program("policy")))
            .dev("lo"),
    ] {
        assert_eq!(
            captured(unchanged.clone()),
            Ok(alone.clone()),
            "{unchanged:?}"
        );
    }
    let on_the_device = Route::to("2001:db8:6::/64")
        .hop(Hop::on("ens6").ahead(&format!("{},", program("audit out dev d2"))))
        .hop(Hop::on("d1").via("fe80::1"));
    let refused = Err(EniError::Unverifiable("routes"));
    assert_eq!(captured(on_the_device), refused);
    let object = fake_routes::json(&[Route::local("::1", "lo"), annotated]);
    let flat = object.replace(
        "\"encap\":{\"encap_type\":\"bpf\",\"in\":\"audit out\"}",
        "\"encap\":\"bpf\",\"in\":\"audit out\"",
    );
    assert_ne!(
        flat, object,
        "premise: the encapsulation in the form of 6.2.0"
    );
    set(&kernel, READ6[1], Some(flat));
    assert_eq!(fixture.host.net_state(&kernel, "ens6"), refused);
}

/// The name behind `endpoint` of a `seg6local` block is a program's
/// annotation, one string inside the object `encap` of an IPv6 route and
/// words as they stand in a line of the IPv4 listing. A multipath route
/// whose next hop on the device holds the annotation `audit oif` beside a
/// next hop on another device refuses the capture, in the complete IPv6
/// listing by that hop's `dev` and in the complete IPv4 listing by the
/// annotation. An IPv6 route of another device with such a program and
/// one next hop, and the same route with a block that names no program,
/// leave the capture unchanged.
#[test]
fn a_multipath_route_with_an_endpoint_program_s_annotation_refuses_the_capture() {
    const COMPLETE4: &str = "ip -4 -o route show table all";
    let fixture = Fixture::new(512);
    let kernel = FakeKernel::new(&fixture.host);
    fixture.file(
        "proc/thread-self/net/if_inet6",
        "fe80000000000000081122fffe334455 03 40 20 80     ens6\n",
    );
    let captured = |route: Route| {
        (kernel.routes6).replace(vec![Route::local("::1", "lo"), route]);
        fixture.host.net_state(&kernel, "ens6")
    };
    let block =
        |members: &str| format!("\"encap\":{{\"encap_type\":\"seg6local\",\"action\":{members}}}");
    let alone = fixture.host.net_state(&kernel, "ens6").unwrap();
    let refused = Err(EniError::Unverifiable("routes"));
    let plain = block("\"End.DX6\",\"nh6\":\"fc00::1\"");
    let program = block("\"End.BPF\",\"endpoint\":\"audit\"");
    let spelled = block("\"End.BPF\",\"endpoint\":\"audit oif\"");
    let single = |block: &str| {
        Route::to("2001:db8:7::/64")
            .ahead(&format!(",{block}"))
            .dev("d1")
    };
    let multipath = Route::to("2001:db8:7::/64")
        .hop(Hop::on("ens6").ahead(&format!("{spelled},")))
        .hop(Hop::on("d1").via("fe80::1"));
    assert_eq!(
        [
            captured(single(&plain)),
            captured(single(&program)),
            captured(multipath),
        ],
        [Ok(alone.clone()), Ok(alone), refused.clone()],
        "(a block with no program, a program on a route of another device, the IPv6 multipath \
         route)"
    );
    (kernel.routes6).replace(vec![Route::local("::1", "lo")]);
    set(
        &kernel,
        COMPLETE4,
        Some(
            "10.70.0.0/16 \\\tnexthop encap seg6local action End.BPF endpoint audit oif dev ens6 weight 1 \\\tnexthop via 10.1.1.1 dev d1 weight 1 \n"
                .to_owned(),
        ),
    );
    assert_eq!(
        fixture.host.net_state(&kernel, "ens6"),
        refused,
        "the IPv4 multipath route"
    );
}

#[test]
fn a_link_s_alias_and_group_leave_the_captured_state_unchanged() {
    let fixture = Fixture::new(512);
    let kernel = FakeKernel::new(&fixture.host);
    let plain = fixture.host.net_state(&kernel, "ens6").unwrap();
    let set = |command: &str, output: String| {
        kernel
            .outputs
            .borrow_mut()
            .insert(command.to_owned(), Some(output));
    };
    let mut link = fake_links::ens6()
        .alias("uplink altname eniB")
        .altname("eniA");
    link.group = "7".to_owned();
    fake_links::script_addresses(&kernel, &link, &[fake_links::ens6_address()]);
    assert_eq!(fixture.host.net_state(&kernel, "ens6").unwrap(), plain);
    // The word `eniB` of the alias is no name of the ENI. The host holds a device of that name,
    // which the rule selects by: a rule by a name that no link holds refuses the capture.
    fixture.netdev("eniB", "0000:00:09.0", "0a:00:00:00:00:09", 0x1003);
    set(
        "ip -4 -o rule show",
        "32765:\tfrom all iif eniB lookup 7\n".into(),
    );
    assert_eq!(
        fixture.host.net_state(&kernel, "ens6"),
        Ok(plain),
        "a rule that names a word of the alias"
    );
    set(
        "ip -4 -o rule show",
        "32765:\tfrom all iif eniA lookup 7\n".into(),
    );
    assert_eq!(
        fixture.host.net_state(&kernel, "ens6"),
        Err(EniError::Unverifiable("rules"))
    );
}

/// A network namespace without IPv6 holds no `if_inet6` table, and `ip`
/// refuses IPv6 route and rule reads there. The capture starts its IPv6
/// program, as on every host, and feeds it no command: the state is
/// captured though each IPv6 listing would fail.
#[test]
fn a_host_without_ipv6_feeds_its_ipv6_program_no_command() {
    let fixture = Fixture::new(512);
    let kernel = FakeKernel::new(&fixture.host);
    assert!(!fixture.root.join("proc/thread-self/net/if_inet6").exists());
    for listing in READ6 {
        set(&kernel, listing, None);
    }
    assert!(fixture.host.net_state(&kernel, "ens6").is_ok());
    let runs = kernel.runs.borrow();
    let ipv6: Vec<&String> = runs.iter().filter(|run| run.starts_with("ip -6")).collect();
    assert!(ipv6.is_empty(), "{ipv6:?}");
    assert!(
        (kernel.starts.borrow().iter()).any(|start| start == "ip -6 -json -details -N -batch -"),
        "the capture starts its IPv6 program on every host"
    );
}

struct Ordered<'k> {
    kernel: &'k FakeKernel,
    events: std::cell::RefCell<Vec<String>>,
    /// Each instant a started program was given to end by, with the program's first two arguments, in order.
    ends: std::cell::RefCell<Vec<(String, std::time::Instant)>>,
}

struct Noted<'k, T: ?Sized> {
    tool: Box<T>,
    /// The first two arguments of the program, which tell the four programs of a capture apart: two
    /// of them open with `-4`.
    arguments: String,
    events: &'k std::cell::RefCell<Vec<String>>,
    ends: &'k std::cell::RefCell<Vec<(String, std::time::Instant)>>,
}

/// The first two of `args`, with a space between them, as [`Noted`] notes a program.
fn noted(args: &[&str]) -> String {
    args.iter().take(2).copied().collect::<Vec<_>>().join(" ")
}

impl<'k> Started for Noted<'k, dyn Started + 'k> {
    fn end_by(&mut self, deadline: std::time::Instant) {
        (self.ends.borrow_mut()).push((self.arguments.clone(), deadline));
        self.tool.end_by(deadline);
    }

    fn feed<'s>(self: Box<Self>, input: &str) -> Box<dyn Fed + 's>
    where
        Self: 's,
    {
        let Noted {
            tool,
            arguments,
            events,
            ends,
        } = *self;
        events.borrow_mut().push(format!("feed {arguments}"));
        Box::new(Noted {
            tool: tool.feed(input),
            arguments,
            events,
            ends,
        })
    }
}

impl<'k> Fed for Noted<'k, dyn Fed + 'k> {
    fn finish(self: Box<Self>) -> std::io::Result<String> {
        self.events
            .borrow_mut()
            .push(format!("finish {}", self.arguments));
        self.tool.finish()
    }
}

impl Kernel for Ordered<'_> {
    fn write(&self, _: &std::path::Path, _: &str) -> std::io::Result<()> {
        unreachable!("a capture writes nothing")
    }

    fn start<'k>(&'k self, program: &str, args: &[&str]) -> std::io::Result<Box<dyn Started + 'k>> {
        Ok(Box::new(Noted {
            tool: self.kernel.start(program, args)?,
            arguments: noted(args),
            events: &self.events,
            ends: &self.ends,
        }))
    }

    /// A settled listing run goes to the fake kernel's same start, with its
    /// census, and its feed and its finish are noted as a plain start's
    /// are.
    fn start_settled_listing<'k>(
        &'k self,
        program: &str,
        args: &[&str],
        census: Option<Box<Census<'k>>>,
    ) -> std::io::Result<Box<dyn Started + 'k>> {
        Ok(Box::new(Noted {
            tool: (self.kernel).start_settled_listing(program, args, census)?,
            arguments: noted(args),
            events: &self.events,
            ends: &self.ends,
        }))
    }

    fn solicit(&self, _: &str, _: Ipv4Addr) -> std::io::Result<()> {
        unreachable!("a capture solicits no neighbor")
    }

    fn settle(&self, _: Duration) {
        unreachable!("a capture waits on its tools alone")
    }

    fn now(&self) -> std::time::Instant {
        self.kernel.now()
    }

    fn open_group(&self, _: &std::path::Path) -> std::io::Result<fs::File> {
        unreachable!("a capture opens no group")
    }

    fn group_status(&self, _: &fs::File) -> std::io::Result<u32> {
        unreachable!("a capture queries no group")
    }

    fn open_device(&self, _: &std::path::Path, _: bool) -> std::io::Result<fs::File> {
        unreachable!("a capture opens no block device")
    }

    fn device_geometry(&self, _: &fs::File) -> std::io::Result<(u32, u64)> {
        unreachable!("a capture reads no block device")
    }

    fn block_size(&self, _: &fs::File) -> std::io::Result<u32> {
        unreachable!("a capture reads no block device")
    }

    fn set_block_size(&self, _: &fs::File, _: u32) -> std::io::Result<()> {
        unreachable!("a capture sets no block size")
    }

    fn sync_device(&self, _: &fs::File) -> std::io::Result<()> {
        unreachable!("a capture syncs no block device")
    }
}

/// A capture feeds each of its four programs before it finishes any, and
/// finishes them in the order in which it fed them. Each program is noted
/// by its first two arguments: the printed IPv4 listings (`-4 -o`), the
/// IPv6 program (`-6 -json`), the JSON listing of the links and the IPv4
/// rules (`-4 -json`) and the address listing (`-json -details`). A trace
/// that noted the first argument alone reads the same where the two
/// programs that open with `-4` are finished the other way round.
#[test]
fn the_capture_feeds_each_program_before_it_finishes_any() {
    let fixture = Fixture::new(512);
    let kernel = Ordered {
        kernel: &FakeKernel::new(&fixture.host),
        events: std::cell::RefCell::default(),
        ends: std::cell::RefCell::default(),
    };
    assert!(fixture.host.net_state(&kernel, "ens6").is_ok());
    assert_eq!(
        *kernel.events.borrow(),
        [
            "feed -4 -o",
            "feed -6 -json",
            "feed -4 -json",
            "feed -json -details",
            "finish -4 -o",
            "finish -6 -json",
            "finish -4 -json",
            "finish -json -details"
        ]
    );
}

/// A kernel that does not say how a program it starts holds a file runs
/// none through [`Kernel::run_holding`]. `Ordered` forwards its starts to
/// the fake kernel and keeps the trait's body for that method: asked for a
/// route batch with an open file, it answers `Unsupported` in a line that
/// names the method, starts, feeds and finishes no program, and the fake
/// kernel runs no command line.
#[test]
fn a_kernel_that_keeps_the_provided_run_holding_is_refused_by_the_method_s_name_and_runs_nothing() {
    let fixture = Fixture::new(512);
    let fake = FakeKernel::new(&fixture.host);
    let kernel = Ordered {
        kernel: &fake,
        events: std::cell::RefCell::default(),
        ends: std::cell::RefCell::default(),
    };
    let held = fs::File::open(&fixture.root).expect("premise: the fixture's root opens");
    let batch = "route replace 10.0.2.0/24 dev if6\n";
    let told = |error: std::io::Error| {
        let named = error.to_string().contains("Kernel::run_holding");
        (error.kind(), named)
    };
    let answer = (kernel.run_holding("ip", &["-batch", "-"], batch, held.as_fd())).map_err(told);
    let (started, ran) = (fake.starts.borrow().len(), fake.runs.borrow().len());
    let noted = kernel.events.borrow().len();
    assert_eq!(
        (answer, started, ran, noted),
        (Err((std::io::ErrorKind::Unsupported, true)), 0, 0, 0),
        "(the answer, as its kind and whether its line names the method; the programs the fake kernel \
         started; the command lines it ran; the feeds and finishes noted)"
    );
}

/// A kernel whose four `ip` programs are live tools under the binder's
/// runner. Each tool is `cat`, fed the listing the fake kernel prints for
/// the program's commands, so the runner reads that listing from a tool and
/// records each wait and signal it gives the tool. The tool of the program
/// whose arguments open with the two words of `failing` reads its input
/// and exits 1: `-4 -o` is the program of the printed IPv4 listings,
/// `-6 -json` the IPv6 program, `-4 -json` the program of the links and
/// the IPv4 rules, and `-json -details` the address listing.
struct Relayed<'k> {
    kernel: &'k FakeKernel,
    failing: Option<[&'static str; 2]>,
}

/// One program of [`Relayed`]: the fake kernel's program, which prints the
/// listing, and the tool that relays it.
struct Relay<'k> {
    listed: Box<dyn Started + 'k>,
    tool: Box<Running>,
}

impl Started for Relay<'_> {
    fn end_by(&mut self, deadline: std::time::Instant) {
        self.listed.end_by(deadline);
        self.tool.end_by(deadline);
    }

    fn feed<'s>(self: Box<Self>, input: &str) -> Box<dyn Fed + 's>
    where
        Self: 's,
    {
        let Relay { listed, tool } = *self;
        let listing = (listed.feed(input).finish()).expect("the fake kernel's listing");
        Started::feed(tool, &listing)
    }
}

impl Kernel for Relayed<'_> {
    fn write(&self, _: &std::path::Path, _: &str) -> std::io::Result<()> {
        unreachable!("a capture writes nothing")
    }

    fn start<'k>(&'k self, _: &str, _: &[&str]) -> std::io::Result<Box<dyn Started + 'k>> {
        unreachable!(
            "a capture starts three of its programs as settled listing runs and one as a plain one"
        )
    }

    /// The address listing's plain listing run is relayed as a settled
    /// one is.
    fn start_listing<'k>(
        &'k self,
        program: &str,
        args: &[&str],
        _: Option<usize>,
    ) -> std::io::Result<Box<dyn Started + 'k>> {
        self.start_settled_listing(program, args, None)
    }

    /// A settled listing run is the fake kernel's same start, which prints
    /// the listing under its census, with one live tool that relays it.
    fn start_settled_listing<'k>(
        &'k self,
        program: &str,
        args: &[&str],
        census: Option<Box<Census<'k>>>,
    ) -> std::io::Result<Box<dyn Started + 'k>> {
        let script = if (self.failing).is_some_and(|failing| args.starts_with(&failing)) {
            "cat >/dev/null; exit 1"
        } else {
            "exec cat"
        };
        Ok(Box::new(Relay {
            listed: (self.kernel).start_settled_listing(program, args, census)?,
            tool: Box::new(Running::new(spawn_sh(script))),
        }))
    }

    fn solicit(&self, _: &str, _: Ipv4Addr) -> std::io::Result<()> {
        unreachable!("a capture solicits no neighbor")
    }

    fn settle(&self, _: Duration) {
        unreachable!("a capture waits on its tools alone")
    }

    fn now(&self) -> std::time::Instant {
        self.kernel.now()
    }

    fn open_group(&self, _: &std::path::Path) -> std::io::Result<fs::File> {
        unreachable!("a capture opens no group")
    }

    fn group_status(&self, _: &fs::File) -> std::io::Result<u32> {
        unreachable!("a capture queries no group")
    }

    fn open_device(&self, _: &std::path::Path, _: bool) -> std::io::Result<fs::File> {
        unreachable!("a capture opens no block device")
    }

    fn device_geometry(&self, _: &fs::File) -> std::io::Result<(u32, u64)> {
        unreachable!("a capture reads no block device")
    }

    fn block_size(&self, _: &fs::File) -> std::io::Result<u32> {
        unreachable!("a capture reads no block device")
    }

    fn set_block_size(&self, _: &fs::File, _: u32) -> std::io::Result<()> {
        unreachable!("a capture sets no block size")
    }

    fn sync_device(&self, _: &fs::File) -> std::io::Result<()> {
        unreachable!("a capture syncs no block device")
    }
}

/// A capture finishes each program it fed ahead of its first judgment of
/// any listing, so a capture that refuses returns with no program
/// left to its drop, which signals the tool and reaps it in a wait with no
/// bound, but the fed first run of its IPv6 program where the route
/// census's reading at that run's feed failed, which no row scripts. Each row runs the capture over four live tools and counts, in the
/// runner's record of its waits and signals, the exits a wait that does
/// not block returned, which a finished run makes, and the signals and
/// blocking waits, which the drop of an unfinished runner makes. The rows:
/// the fixture's listings, which the capture admits; an IPv4 listing with
/// a route that holds a program's annotation; an IPv4 program that exits
/// 1; that refused IPv4 listing beside an IPv6 program that exits 1, which
/// answers the listing's refusal, since the IPv6 run's failure is judged
/// behind the judgment of each route line of the IPv4 listing; an IPv6
/// program that exits 1 beside the admitted IPv4 listing; a JSON program
/// that exits 1; the refused IPv4 listing beside such a JSON program; a
/// program of the links and the IPv4 rules that exits 1; and the refused
/// IPv4 listing beside such a program, which answers the listing's
/// refusal, since that program's failure is judged behind the words of
/// the IPv4 rules' printed lines.
#[test]
fn a_capture_finishes_each_fed_program_and_a_refusal_leaves_none_to_its_drop() {
    crate::exact_child::run(
        "bind::eni_tests::a_capture_finishes_each_fed_program_and_a_refusal_leaves_none_to_its_drop",
        Duration::from_secs(60),
        || {
            const COMPLETE: &str = "ip -4 -o route show table all";
            const EXITED: Act = Act::Wait {
                by: By::Descriptor,
                block: false,
                found: Found::Exited,
            };
            let fixture = Fixture::new(512);
            let kernel = FakeKernel::new(&fixture.host);
            fixture.file(
                "proc/thread-self/net/if_inet6",
                "fe80000000000000081122fffe334455 03 40 20 80     ens6\n",
            );
            let alone = fixture.host.net_state(&kernel, "ens6").unwrap();
            let captured = |annotated: bool, failing: Option<[&'static str; 2]>| {
                let before = annotated.then(|| {
                    kernel.outputs.borrow_mut().insert(
                        COMPLETE.to_owned(),
                        Some(
                            "10.60.0.0/16  encap bpf in audit out via 10.1.1.1 dev d1\n".to_owned(),
                        ),
                    )
                });
                let relayed = Relayed {
                    kernel: &kernel,
                    failing,
                };
                let state = fixture.host.net_state(&relayed, "ens6");
                match before {
                    Some(Some(before)) => {
                        kernel
                            .outputs
                            .borrow_mut()
                            .insert(COMPLETE.to_owned(), before);
                    }
                    Some(None) => {
                        kernel.outputs.borrow_mut().remove(COMPLETE);
                    }
                    None => {}
                }
                let acts = tool::acts();
                let exits = acts.iter().filter(|act| **act == EXITED).count();
                let dropped = acts
                    .iter()
                    .filter(|act| matches!(act, Act::Signal(_) | Act::Wait { block: true, .. }))
                    .count();
                (state.map(|state| state == alone), exits, dropped)
            };
            let refused = |detail| Err(EniError::Unverifiable(detail));
            assert_eq!(
                [
                    captured(false, None),
                    captured(true, None),
                    captured(false, Some(["-4", "-o"])),
                    captured(true, Some(["-6", "-json"])),
                    captured(false, Some(["-6", "-json"])),
                    captured(false, Some(["-json", "-details"])),
                    captured(true, Some(["-json", "-details"])),
                    captured(false, Some(["-4", "-json"])),
                    captured(true, Some(["-4", "-json"])),
                ],
                [
                    (Ok(true), 4, 0),
                    (refused("routes"), 4, 0),
                    (refused("ip"), 4, 0),
                    (refused("routes"), 4, 0),
                    (refused("ip"), 4, 0),
                    (refused("ip"), 4, 0),
                    (refused("ip"), 4, 0),
                    (refused("ip"), 4, 0),
                    (refused("routes"), 4, 0),
                ],
                "(the capture's answer, the exits its runs' waits returned, the signals and blocking waits of \
                 a drop) for: the fixture's listings, a refused IPv4 listing, a failed IPv4 program, a refused \
                 IPv4 listing beside a failed IPv6 program, a failed IPv6 program, a failed JSON program, a \
                 refused IPv4 listing beside a failed JSON program, a failed program of the links and the \
                 IPv4 rules, a refused IPv4 listing beside such a program"
            );
        },
    );
}

/// The kernel's `broadcast` entry of an address's prefix broadcast is
/// derived below a /31 prefix, with or without `broadcast`, and refuses on a /31,
/// whose two addresses are both hosts.
#[test]
fn the_prefix_broadcast_entry_is_derived_below_a_31_prefix_alone() {
    let fixture = Fixture::new(512);
    let kernel = FakeKernel::new(&fixture.host);
    for (address, broadcast, admitted) in [
        ("10.0.2.5/24", "10.0.2.255", true),
        ("10.0.2.4/31", "10.0.2.5", false),
    ] {
        let local = address.split('/').next().unwrap();
        let prefix = address.split('/').nth(1).unwrap().parse().unwrap();
        fake_links::script_addresses(
            &kernel,
            &fake_links::ens6(),
            &[inet("10.0.1.5", 24), inet(local, prefix)],
        );
        let mut outputs = kernel.outputs.borrow_mut();
        outputs.insert(
            "ip -4 -o route show table all dev ens6".into(),
            Some(format!(
                "broadcast {broadcast} table local proto kernel scope link src {local}\n"
            )),
        );
        drop(outputs);
        let captured = fixture.host.net_state(&kernel, "ens6");
        if admitted {
            assert!(captured.is_ok(), "{address}: {captured:?}");
        } else {
            assert_eq!(captured, Err(EniError::Unverifiable("routes")), "{address}");
        }
    }
}

/// The capture admits a local-table route of a captured address when the
/// route reads `local` with `scope host` or `broadcast` with `scope link`,
/// names as `src` the first captured address of the same prefix, and ends
/// there or with `linkdown`. A secondary address's routes name its primary
/// as `src`. The capture refuses with `"routes"` a `proto kernel` route
/// whose scope or `src` differs, or that adds a `metric`.
#[test]
fn a_local_table_route_is_admitted_only_with_its_derived_scope_and_source() {
    let fixture = Fixture::new(512);
    let kernel = FakeKernel::new(&fixture.host);
    let routes = "ip -4 -o route show table all dev ens6".to_owned();
    fake_links::script_addresses(
        &kernel,
        &fake_links::ens6(),
        &[
            inet("10.0.1.5", 24).broadcast("10.0.1.255"),
            inet("10.0.1.133", 25).broadcast("10.0.1.255"),
            inet("10.0.1.6", 24)
                .broadcast("10.0.1.255")
                .flag("secondary"),
        ],
    );
    let derived = "local 10.0.1.5 table local proto kernel scope host src 10.0.1.5\n\
                   local 10.0.1.6 table local proto kernel scope host src 10.0.1.5\n\
                   local 10.0.1.133 table local proto kernel scope host src 10.0.1.133\n\
                   broadcast 10.0.1.255 table local proto kernel scope link src 10.0.1.5 linkdown\n\
                   broadcast 10.0.1.255 table local proto kernel scope link src 10.0.1.133\n";
    let set = |output: String| {
        kernel
            .outputs
            .borrow_mut()
            .insert(routes.clone(), Some(output));
    };
    set(derived.into());
    let captured = fixture.host.net_state(&kernel, "ens6");
    assert!(captured.is_ok(), "{captured:?}");
    for route in [
        "local 10.0.1.5 table local proto kernel scope host src 10.0.1.5 metric 7",
        "local 10.0.1.5 table local proto kernel scope link src 10.0.1.5",
        "local 10.0.1.5 table local proto kernel scope host src 10.0.1.9",
        "local 10.0.1.5 table local proto kernel scope host",
        "local 10.0.1.6 table local proto kernel scope host src 10.0.1.6",
        "local 10.0.1.133 table local proto kernel scope host src 10.0.1.5",
        "broadcast 10.0.1.255 table local proto kernel scope host src 10.0.1.5",
        "broadcast 10.0.1.255 table local proto kernel scope link src 10.0.1.6",
        "broadcast 10.0.1.255 table local proto kernel scope link src 10.0.1.5 metric 9",
        "broadcast 10.0.1.255 table local scope link src 10.0.1.5 proto kernel",
    ] {
        set(format!("{derived}{route}\n"));
        assert_eq!(
            fixture.host.net_state(&kernel, "ens6"),
            Err(EniError::Unverifiable("routes")),
            "{route}"
        );
    }
}

/// The capture records the device's MTU as the kernel reports it, 1500 or
/// 9001, and refuses a missing, zero, malformed or overflowing value; a
/// `broadcast` that is no string of an IPv4 address refuses too, while an
/// address without `broadcast` keeps none.
#[test]
fn the_mtu_and_broadcast_address_are_captured_or_refused() {
    let fixture = Fixture::new(512);
    let kernel = FakeKernel::new(&fixture.host);
    let mtu = fixture.host.sys.join("class/net/ens6/mtu");
    for value in [1500, 9001] {
        fs::write(&mtu, format!("{value}\n")).unwrap();
        assert_eq!(
            fixture.host.net_state(&kernel, "ens6").unwrap().mtu.get(),
            value
        );
    }
    for value in ["0", "jumbo", "4294967296", ""] {
        fs::write(&mtu, format!("{value}\n")).unwrap();
        assert_eq!(
            fixture.host.net_state(&kernel, "ens6"),
            Err(EniError::Unverifiable("mtu")),
            "{value:?}"
        );
    }
    fs::remove_file(&mtu).unwrap();
    assert_eq!(
        fixture.host.net_state(&kernel, "ens6"),
        Err(EniError::Unverifiable("mtu"))
    );
    fs::write(&mtu, "9001\n").unwrap();
    let script = |address: Address| {
        fake_links::script_addresses(&kernel, &fake_links::ens6(), &[address]);
    };
    for address in [
        inet("10.0.1.5", 24).broadcast("scope"),
        inet("10.0.1.5", 24).broadcast("10.0.1"),
        inet("10.0.1.5", 24).with(",\"broadcast\":167772671"),
    ] {
        let words = format!("{address:?}");
        script(address);
        assert_eq!(
            fixture.host.net_state(&kernel, "ens6"),
            Err(EniError::Unverifiable("addresses")),
            "{words}"
        );
    }
    script(inet("10.0.1.5", 24));
    assert_eq!(
        fixture.host.net_state(&kernel, "ens6").unwrap().addresses,
        ["10.0.1.5/24"]
    );
}

/// The fixture, its kernel and its ENI, with the neighbor file of `ens6`
/// replaced by `entries`.
fn resolving(entries: &str) -> (Fixture, FakeKernel, super::eni::Eni) {
    let fixture = Fixture::new(512);
    fs::write(fixture.root.join("neigh/ens6"), entries).unwrap();
    let kernel = FakeKernel::new(&fixture.host);
    let eni = fixture.host.resolve_eni(&FakeMetadata::new(), ENI).unwrap();
    (fixture, kernel, eni)
}

/// A stale entry's old MAC gives way to the one a fresh resolution finds:
/// each stale hop's entry is removed once, before the solicitations, and
/// the peers that share the gateway share its one resolution, while the
/// device's entries for other addresses stay as they were.
#[test]
fn a_stale_next_hop_resolves_afresh() {
    let gateway = Ipv4Addr::new(10, 0, 1, 1);
    let neighbor = Ipv4Addr::new(10, 0, 1, 12);
    let others = neighbor_entry("10.0.1.9", Some("0a:00:00:00:01:09"), "REACHABLE")
        + &neighbor_entry("10.0.1.12", Some("0a:00:00:00:0f:12"), "STALE")
        + &neighbor_entry("10.0.1.50", Some("0a:00:00:00:01:50"), "STALE");
    for state in ["STALE", "DELAY", "PROBE"] {
        let entries = neighbor_entry("10.0.1.1", Some("0a:00:00:00:0f:0f"), state) + &others;
        let (fixture, kernel, eni) = resolving(&entries);
        kernel.answers.borrow_mut().extend([
            (gateway, "0a:00:00:00:01:01"),
            (neighbor, "0a:00:00:00:01:12"),
        ]);
        let peers = [
            Ipv4Addr::new(10, 0, 2, 7),
            Ipv4Addr::new(10, 0, 3, 8),
            neighbor,
        ];
        assert_eq!(
            fixture.host.next_hops(&kernel, &eni, &peers).unwrap(),
            [
                (peers[0], [0x0a, 0, 0, 0, 1, 1]),
                (peers[1], [0x0a, 0, 0, 0, 1, 1]),
                (peers[2], [0x0a, 0, 0, 0, 1, 0x12]),
            ],
            "{state}"
        );
        assert_eq!(
            *kernel.solicits.borrow(),
            ["10.0.1.1 dev ens6", "10.0.1.12 dev ens6"],
            "{state}"
        );
        let removals: Vec<String> = kernel
            .runs
            .borrow()
            .iter()
            .filter(|run| run.contains("neigh flush"))
            .cloned()
            .collect();
        assert_eq!(
            removals,
            [
                "ip -4 neigh flush to 10.0.1.1 dev ens6",
                "ip -4 neigh flush to 10.0.1.12 dev ens6",
            ],
            "{state}"
        );
        let table = fs::read_to_string(fixture.root.join("neigh/ens6")).unwrap();
        let kept =
            "{\"dst\":\"10.0.1.50\",\"lladdr\":\"0a:00:00:00:01:50\",\"state\":[\"STALE\"]}\n";
        assert!(table.contains(kept), "{state}");
        for old in ["0a:00:00:00:0f:0f", "0a:00:00:00:0f:12"] {
            assert!(
                !table.contains(old),
                "{state}: the table behind the resolution holds no entry with {old}"
            );
        }
    }
}

/// A hop whose entry never confirms has its entry removed once, before its
/// first solicitation, and is solicited once a round until the rounds end in
/// `NextHop`; a failed, incomplete or `NONE` entry starts the same way, and
/// a hop with no entry is solicited with no removal.
#[test]
fn an_unconfirmed_next_hop_is_removed_once_and_refused() {
    let hop = Ipv4Addr::new(10, 0, 1, 9);
    for entry in [
        neighbor_entry("10.0.1.9", Some("0a:00:00:00:01:09"), "STALE"),
        neighbor_entry("10.0.1.9", None, "FAILED"),
        neighbor_entry("10.0.1.9", None, "INCOMPLETE"),
        neighbor_entry("10.0.1.9", None, "NONE"),
        neighbor_entry("10.0.1.9", Some("0a:00:00:00:01:09"), "NONE"),
        String::new(),
    ] {
        let (fixture, kernel, eni) = resolving(&entry);
        assert_eq!(
            fixture.host.next_hops(&kernel, &eni, &[hop]),
            Err(EniError::NextHop(hop)),
            "{entry:?}"
        );
        assert_eq!(*kernel.solicits.borrow(), ["10.0.1.9 dev ens6"; 5]);
        let removals = kernel
            .runs
            .borrow()
            .iter()
            .filter(|run| run.contains("neigh flush"))
            .count();
        assert_eq!(removals, usize::from(!entry.is_empty()), "{entry:?}");
    }
}

/// The rounds wait by elapsed time on the kernel's clock: reads that take
/// time shorten the waits after them, and a read slower than the next
/// read's target skips that wait. A read waits for its target and then
/// lists the proxy entries and the ordinary entries, one right behind
/// the other, so neither listing's time counts toward the read's own
/// wait: a round of four reads ends 40 ms behind its last target at
/// 40 ms a read, and at 1,500 ms a read the first read of a round alone
/// waits.
#[test]
fn the_rounds_wait_by_elapsed_time() {
    let hop = Ipv4Addr::new(10, 0, 1, 9);
    for (cost, total) in [(40, 5240), (1500, 31505)] {
        let (fixture, kernel, eni) = resolving("");
        // A read is two command lines, one of each of its listings, and the fake charges each
        // its cost.
        kernel.run_cost.set(Duration::from_millis(cost) / 2);
        let started = kernel.now();
        assert_eq!(
            fixture.host.next_hops(&kernel, &eni, &[hop]),
            Err(EniError::NextHop(hop))
        );
        assert_eq!(
            kernel.now() - started,
            Duration::from_millis(total),
            "{cost} ms a read"
        );
    }
}

/// A read lists the proxy entries no earlier than its instant, as it lists the ordinary entries: a proxy entry
/// of a hop that arrives during a read's wait, beside the hop's reachable entry, refuses the hop as `Neighbor`
/// at that read. The entry leaves again ahead of the read's lookup, so the listing alone shows it, and a read that
/// listed the proxy entries ahead of its wait would take the hop's MAC from the reachable entry. Without the proxy
/// entry the same read resolves the hop.
#[test]
fn a_proxy_entry_that_arrives_during_a_read_s_wait_refuses_its_hop() {
    let hop = Ipv4Addr::new(10, 0, 1, 9);
    for (proxied, answer) in [
        (true, Err(EniError::Neighbor(hop))),
        (false, Ok(vec![(hop, [0x0a, 0, 0, 0, 1, 9])])),
    ] {
        let (fixture, kernel, eni) = resolving("");
        kernel.show_absent(1, 4);
        let root = fixture.root.clone();
        let arrive: Box<dyn FnOnce()> = Box::new(move || {
            let reachable = neighbor_entry("10.0.1.9", Some("0a:00:00:00:01:09"), "REACHABLE");
            fs::write(root.join("neigh/ens6"), reachable).unwrap();
            if proxied {
                fs::create_dir_all(root.join("proxy")).unwrap();
                let entry = Entry::at("10.0.1.9").flag("proxy").line();
                fs::write(root.join("proxy/ens6"), entry).unwrap();
            }
        });
        // The waits of the round's first two reads pass with no change, and the entries arrive in
        // the third's.
        let idle = || -> Box<dyn FnOnce()> { Box::new(|| ()) };
        (kernel.on_settle.borrow_mut()).extend([idle(), idle(), arrive]);
        assert_eq!(
            fixture.host.next_hops(&kernel, &eni, &[hop]),
            answer,
            "with a proxy entry: {proxied}"
        );
        assert!(
            kernel.on_settle.borrow().is_empty(),
            "premise: the entries arrived in the third read's wait"
        );
        assert_eq!(
            *kernel.solicits.borrow(),
            ["10.0.1.9 dev ens6"],
            "with a proxy entry: {proxied}"
        );
        assert_eq!(
            kernel.lookups.borrow().len(),
            if proxied { 3 } else { 4 },
            "a read looks its hop up, but for the one that a listed entry refuses: {proxied}"
        );
    }
}

/// A kernel whose settled listing run holds its runs to the deadline the tool runner gives them: the runner's
/// total (`LIMITS` in `tool.rs`) behind the run's start, on the fake kernel's clock. The run is the fake kernel's
/// one answer, taken behind two runs that each last `run` on that clock, and it fails as `TimedOut` where one of
/// the two ends past the deadline. `started` counts the settled listing runs started. Every other call a
/// neighbor resolution makes is the fake kernel's own.
struct Deadlined<'k> {
    kernel: &'k FakeKernel,
    run: std::rc::Rc<std::cell::Cell<Duration>>,
    started: std::cell::Cell<usize>,
}

/// A settled listing run of [`Deadlined`]: the fake kernel's run, started or fed, with the deadline its start
/// gave it.
struct Bounded<'k, T: ?Sized> {
    clock: &'k std::cell::Cell<std::time::Instant>,
    run: &'k std::cell::Cell<Duration>,
    deadline: std::time::Instant,
    listed: Box<T>,
}

impl<'k> Started for Bounded<'k, dyn Started + 'k> {
    fn end_by(&mut self, deadline: std::time::Instant) {
        self.deadline = self.deadline.min(deadline);
        self.listed.end_by(deadline);
    }

    fn feed<'s>(self: Box<Self>, input: &str) -> Box<dyn Fed + 's>
    where
        Self: 's,
    {
        let Bounded {
            clock,
            run,
            deadline,
            listed,
        } = *self;
        Box::new(Bounded {
            clock,
            run,
            deadline,
            listed: listed.feed(input),
        })
    }
}

impl<'k> Fed for Bounded<'k, dyn Fed + 'k> {
    fn finish(self: Box<Self>) -> std::io::Result<String> {
        for _ in 0..2 {
            self.clock.set(self.clock.get() + self.run.get());
            if self.clock.get() > self.deadline {
                return Err(std::io::ErrorKind::TimedOut.into());
            }
        }
        self.listed.finish()
    }
}

impl Kernel for Deadlined<'_> {
    fn write(&self, _: &std::path::Path, _: &str) -> std::io::Result<()> {
        unreachable!("a neighbor resolution of fresh hops writes nothing")
    }

    fn start<'k>(&'k self, program: &str, args: &[&str]) -> std::io::Result<Box<dyn Started + 'k>> {
        self.kernel.start(program, args)
    }

    /// A settled listing run takes its deadline here, at its start.
    fn start_settled_listing<'k>(
        &'k self,
        program: &str,
        args: &[&str],
        census: Option<Box<Census<'k>>>,
    ) -> std::io::Result<Box<dyn Started + 'k>> {
        self.started.set(self.started.get() + 1);
        Ok(Box::new(Bounded {
            clock: &self.kernel.clock,
            run: &self.run,
            deadline: self.kernel.now() + tool::LIMITS.total,
            listed: (self.kernel).start_settled_listing(program, args, census)?,
        }))
    }

    fn solicit(&self, netdev: &str, hop: Ipv4Addr) -> std::io::Result<()> {
        self.kernel.solicit(netdev, hop)
    }

    fn settle(&self, interval: Duration) {
        self.kernel.settle(interval);
    }

    fn now(&self) -> std::time::Instant {
        self.kernel.now()
    }

    fn open_group(&self, _: &std::path::Path) -> std::io::Result<fs::File> {
        unreachable!("a neighbor resolution opens no group")
    }

    fn group_status(&self, _: &fs::File) -> std::io::Result<u32> {
        unreachable!("a neighbor resolution queries no group")
    }

    fn open_device(&self, _: &std::path::Path, _: bool) -> std::io::Result<fs::File> {
        unreachable!("a neighbor resolution opens no block device")
    }

    fn device_geometry(&self, _: &fs::File) -> std::io::Result<(u32, u64)> {
        unreachable!("a neighbor resolution reads no block device")
    }

    fn block_size(&self, _: &fs::File) -> std::io::Result<u32> {
        unreachable!("a neighbor resolution reads no block device")
    }

    fn set_block_size(&self, _: &fs::File, _: u32) -> std::io::Result<()> {
        unreachable!("a neighbor resolution sets no block size")
    }

    fn sync_device(&self, _: &fs::File) -> std::io::Result<()> {
        unreachable!("a neighbor resolution syncs no block device")
    }
}

/// A read's wait for its instant ends ahead of its proxy listing's start, so the listing's runs keep the whole
/// deadline they share. The hop's reachable entry arrives in the wait of a round's fourth read, which lasts
/// 900 ms, and the two runs of that read's proxy listing then last 14.6 s each: 29.2 s, which lie inside the 30 s
/// of a run's deadline where it is counted from a start behind the wait and 100 ms past it where it is counted
/// from a start ahead of the wait. The read takes the listing and resolves the hop from its ordinary entry; a
/// read that started its proxy listing ahead of its wait would be refused with `neighbors`. The second row is the
/// kernel's control: runs of 15.1 s each pass the deadline wherever it is counted from, and the read is refused.
/// Each resolution starts five settled listing runs: one for the read ahead of the solicitation, whose instant
/// has come when it is asked, and one for each of the round's four reads.
#[test]
fn a_read_s_wait_ends_ahead_of_its_proxy_listing_s_start_so_its_runs_keep_their_whole_deadline() {
    let hop = Ipv4Addr::new(10, 0, 1, 9);
    for (run, answer) in [
        (14_600, Ok(vec![(hop, [0x0a, 0, 0, 0, 1, 9])])),
        (15_100, Err(EniError::Unverifiable("neighbors"))),
    ] {
        let (fixture, fake, eni) = resolving("");
        let kernel = Deadlined {
            kernel: &fake,
            run: std::rc::Rc::default(),
            started: std::cell::Cell::new(0),
        };
        let (root, lasting) = (fixture.root.clone(), std::rc::Rc::clone(&kernel.run));
        let arrive: Box<dyn FnOnce()> = Box::new(move || {
            let reachable = neighbor_entry("10.0.1.9", Some("0a:00:00:00:01:09"), "REACHABLE");
            fs::write(root.join("neigh/ens6"), reachable).unwrap();
            lasting.set(Duration::from_millis(run));
        });
        // The waits of the round's first three reads pass with no change, and the fourth's brings the
        // hop's entry and the length of that read's proxy runs.
        let idle = || -> Box<dyn FnOnce()> { Box::new(|| ()) };
        (fake.on_settle.borrow_mut()).extend([idle(), idle(), idle(), arrive]);
        assert_eq!(
            fixture.host.next_hops(&kernel, &eni, &[hop]),
            answer,
            "proxy runs of {run} ms each behind a wait of 900 ms"
        );
        assert!(
            fake.on_settle.borrow().is_empty(),
            "premise: the entry arrived in the fourth read's wait"
        );
        assert_eq!(
            kernel.started.get(),
            5,
            "the settled listing runs started, one a read: {run} ms"
        );
    }
}

/// A wait that ends ahead of a read's instant refuses the read with `neighbors` ahead of its proxy listing's
/// start: the read starts no program and so feeds no listing. The read ahead of the solicitation, whose instant
/// has come when it is asked, starts the programs of its two listings and makes its lookup, and the round's first
/// read, whose wait ends early, does none of it. That wait asks for 1 ms. In the first row it ends with the clock
/// where it stood, and in the second with
/// the clock 999 microseconds on, one microsecond ahead of the instant: a read that asked only whether its wait
/// moved the clock, or that counted what the wait left of its interval in whole milliseconds, would take the
/// second wait as run out. The hop's entry stands reachable from its solicitation on, so a read that went on
/// behind such a wait would resolve the hop ahead of its instant, and one that started its proxy listing ahead of
/// the wait would leave a third program started.
#[test]
fn a_wait_that_ends_ahead_of_a_read_s_instant_refuses_the_read_with_no_listing_started() {
    // The interval of the wait ahead of a round's first read of the neighbor table.
    const WAIT: Duration = Duration::from_millis(1);
    let hop = Ipv4Addr::new(10, 0, 1, 9);
    for progress in [Duration::ZERO, Duration::from_micros(999)] {
        let (fixture, kernel, eni) = resolving("");
        let kernel = std::rc::Rc::new(kernel);
        kernel.answers.borrow_mut().insert(hop, "0a:00:00:00:01:09");
        if progress.is_zero() {
            kernel.settle_ends_early.set(true);
        } else {
            // The fake's wait moves its clock by the whole interval and then runs the next of these
            // steps, which takes the clock back by what the row's wait falls short.
            let (fake, short) = (std::rc::Rc::clone(&kernel), WAIT - progress);
            let fall_short = move || fake.clock.set(fake.clock.get() - short);
            kernel.on_settle.borrow_mut().push(Box::new(fall_short));
        }
        let from = kernel.now();
        assert_eq!(
            fixture.host.next_hops(&*kernel, &eni, &[hop]),
            Err(EniError::Unverifiable("neighbors")),
            "a wait of {WAIT:?} that ends {progress:?} on"
        );
        assert_eq!(
            kernel.now() - from,
            progress,
            "premise: the clock's progress across the resolution is that of its one wait"
        );
        assert_eq!(*kernel.solicits.borrow(), ["10.0.1.9 dev ens6"]);
        assert_eq!(
            *kernel.starts.borrow(),
            ["ip -4 -json -N -batch -"; 2],
            "the programs the resolution started beside a wait that ends {progress:?} on"
        );
        assert_eq!(kernel.lookups.borrow().len(), 1, "{progress:?}");
        assert_eq!(
            *kernel.lookup_starts.borrow(),
            ["ip -4 -json -N -force -batch -"],
            "the first read's run of lookups alone: the read whose wait ends {progress:?} on starts none"
        );
    }
}

/// A proxy entry for a hop refuses it as `Neighbor`, alone or beside an
/// ordinary entry in any state, with both tables left in place and nothing
/// flushed or solicited. The kernel keeps proxy entries apart from the
/// neighbor table, and `ip` lists them only for `neigh show proxy`, so a read
/// of the `nud all` listing alone would resolve the hop from its `REACHABLE`
/// entry, or solicit it as absent: the lookup of the read shows the hop absent
/// in each row and takes no listed entry back. A proxy entry inside its row for
/// an address no peer routes through refuses nothing.
#[test]
fn a_proxy_entry_refuses_its_hop_beside_or_without_an_ordinary_entry() {
    let hop = Ipv4Addr::new(10, 0, 1, 9);
    let proxy = |fixture: &Fixture, entries: &str| {
        fs::create_dir_all(fixture.root.join("proxy")).unwrap();
        fs::write(fixture.root.join("proxy/ens6"), entries).unwrap();
    };
    let listed = |address: &str| Entry::at(address).flag("proxy").line();
    for beside in [
        String::new(),
        neighbor_entry("10.0.1.9", Some("0a:00:00:00:01:09"), "REACHABLE"),
        neighbor_entry("10.0.1.9", Some("0a:00:00:00:01:09"), "PERMANENT"),
        neighbor_entry("10.0.1.9", Some("0a:00:00:00:01:09"), "STALE"),
    ] {
        let (fixture, kernel, eni) = resolving(&beside);
        kernel.show_absent(1, 21);
        proxy(&fixture, &listed("10.0.1.9"));
        assert_eq!(
            fixture.host.next_hops(&kernel, &eni, &[hop]),
            Err(EniError::Neighbor(hop)),
            "{beside:?}"
        );
        assert!(kernel.solicits.borrow().is_empty(), "{beside:?}");
        assert!(
            kernel.lookups.borrow().is_empty(),
            "a listed entry refuses ahead of the lookup: {beside:?}"
        );
        assert_eq!(
            fs::read_to_string(fixture.root.join("neigh/ens6")).unwrap(),
            beside,
            "left in place"
        );
        assert_eq!(
            fs::read_to_string(fixture.root.join("proxy/ens6")).unwrap(),
            listed("10.0.1.9")
        );
    }
    let entries = neighbor_entry("10.0.1.9", Some("0a:00:00:00:01:09"), "REACHABLE");
    let (fixture, kernel, eni) = resolving(&entries);
    proxy(&fixture, &listed("10.0.1.40"));
    assert_eq!(
        fixture.host.next_hops(&kernel, &eni, &[hop]),
        Ok(vec![(hop, [0x0a, 0, 0, 0, 1, 9])])
    );
}

/// The kernel holds a proxy entry of no device for every device, and a
/// proxy listing asked by the ENI's device leaves it out. The read asks
/// the listing by no device: a proxy entry of no device refuses its hop
/// beside the hop's reachable entry, with nothing flushed or solicited,
/// as an entry of the ENI's device does, and an entry of another device
/// leaves the hop its MAC. The lookup shows the hop absent beside each
/// listed entry, so the listing alone can refuse it.
#[test]
fn a_proxy_entry_of_no_device_refuses_its_hop_and_one_of_another_device_does_not() {
    let hop = Ipv4Addr::new(10, 0, 1, 9);
    let entries = neighbor_entry("10.0.1.9", Some("0a:00:00:00:01:09"), "REACHABLE");
    let proxied = Entry::at("10.0.1.9").flag("proxy").line();
    for table in [PROXIES_OF_NO_DEVICE, "proxy/ens6"] {
        let (fixture, kernel, eni) = resolving(&entries);
        fs::create_dir_all(fixture.root.join("proxy")).unwrap();
        fs::write(fixture.root.join("proxy/ens7"), &proxied).unwrap();
        fs::write(fixture.root.join(table), &proxied).unwrap();
        kernel.show_absent(1, 1);
        let runs = kernel.runs.borrow().len();
        assert_eq!(
            fixture.host.next_hops(&kernel, &eni, &[hop]),
            Err(EniError::Neighbor(hop)),
            "{table}"
        );
        assert!(kernel.solicits.borrow().is_empty(), "{table}");
        assert_eq!(kernel.runs.borrow()[runs..], READ, "{table}");
        assert!(
            kernel.lookups.borrow().is_empty(),
            "a listed entry refuses ahead of the lookup: {table}"
        );
    }
    let (fixture, kernel, eni) = resolving(&entries);
    fs::create_dir_all(fixture.root.join("proxy")).unwrap();
    fs::write(fixture.root.join("proxy/ens7"), &proxied).unwrap();
    assert_eq!(
        fixture.host.next_hops(&kernel, &eni, &[hop]),
        Ok(vec![(hop, [0x0a, 0, 0, 0, 1, 9])])
    );
    assert_eq!(
        kernel.lookups.borrow().len(),
        1,
        "an entry of another device alone goes on to the lookup"
    );
}

/// A table of the fixture that stands and is no text fails the listing
/// that prints it, which refuses the read with nothing solicited and the
/// table's bytes as they were. A table no test wrote lists nothing, as
/// the proxy tables of every other case do.
#[test]
fn a_fixture_table_that_is_no_text_fails_its_listing() {
    let hop = Ipv4Addr::new(10, 0, 1, 9);
    let entries = neighbor_entry("10.0.1.9", Some("0a:00:00:00:01:09"), "REACHABLE");
    for table in [
        "proxy/ens6",
        "proxy/ens7",
        PROXIES_OF_NO_DEVICE,
        "neigh/ens6",
    ] {
        let (fixture, kernel, eni) = resolving(&entries);
        fs::create_dir_all(fixture.root.join("proxy")).unwrap();
        fs::write(fixture.root.join(table), b"\xff\n").unwrap();
        assert_eq!(
            fixture.host.next_hops(&kernel, &eni, &[hop]),
            Err(EniError::Unverifiable("neighbors")),
            "{table}"
        );
        assert!(kernel.solicits.borrow().is_empty(), "{table}");
        assert_eq!(fs::read(fixture.root.join(table)).unwrap(), b"\xff\n");
    }
}

/// `NOARP` entries, entries with the member `proxy`, with a hardware
/// address that is no MAC, with an unknown state or with two, reachable
/// entries with no hardware address, and reachable or
/// permanent entries whose MAC is zero, multicast or broadcast, refuse as
/// `Neighbor` with the entry left in place and nothing solicited.
#[test]
fn untrusted_neighbor_entries_refuse_without_removal() {
    let hop = Ipv4Addr::new(10, 0, 1, 9);
    let own = |mac: &str| Entry::at("10.0.1.9").lladdr(mac);
    let whole = own("0a:00:00:00:01:09");
    for entry in [
        whole.clone().state("NOARP"),
        whole.clone().flag("proxy").state("REACHABLE"),
        own("0a:00:00:00:01").state("REACHABLE"),
        own("0a:00:00:00:01").state("STALE"),
        whole.clone().state("GONE"),
        whole.clone().state("STALE").state("REACHABLE"),
        Entry::at("10.0.1.9").state("REACHABLE"),
        own("00:00:00:00:00:00").state("REACHABLE"),
        own("01:00:5e:00:00:09").state("REACHABLE"),
        own("ff:ff:ff:ff:ff:ff").state("PERMANENT"),
    ] {
        let entry = &entry.line();
        let (fixture, kernel, eni) = resolving(entry);
        assert_eq!(
            fixture.host.next_hops(&kernel, &eni, &[hop]),
            Err(EniError::Neighbor(hop)),
            "{entry:?}"
        );
        assert!(kernel.solicits.borrow().is_empty(), "{entry:?}");
        assert_eq!(
            &fs::read_to_string(fixture.root.join("neigh/ens6")).unwrap(),
            entry,
            "left in place"
        );
    }
    // A router entry that is reachable needs nothing more, and entries of
    // addresses no peer routes through that stand inside the listing's row
    // refuse nothing.
    let entries = &super::fake_neighbors::table(&[
        Entry::at("224.0.0.251")
            .lladdr("01:00:5e:00:00:fb")
            .state("NOARP"),
        Entry::at("10.0.1.40")
            .lladdr("0a:00:00:00:01:40")
            .flag("proxy")
            .state("REACHABLE"),
        whole.flag("router").state("REACHABLE"),
    ]);
    let (fixture, kernel, eni) = resolving(entries);
    assert_eq!(
        fixture.host.next_hops(&kernel, &eni, &[hop]),
        Ok(vec![(hop, [0x0a, 0, 0, 0, 1, 9])])
    );
    assert_eq!(
        &fs::read_to_string(fixture.root.join("neigh/ens6")).unwrap(),
        entries
    );

    // A solicitation whose send fails still resolves from the kernel's
    // answer.
    let (fixture, kernel, eni) = resolving("");
    kernel.answers.borrow_mut().insert(hop, "0a:00:00:00:01:09");
    kernel.solicit_fails.set(true);
    assert_eq!(
        fixture.host.next_hops(&kernel, &eni, &[hop]),
        Ok(vec![(hop, [0x0a, 0, 0, 0, 1, 9])])
    );
}

/// `ip` prints an entry's `NDA_PROTOCOL` as the member `protocol` behind its
/// state, as its number under `-N`. A release later than the supported
/// ones prints the flag of an externally validated
/// entry as the member `extern_valid` ahead of it. The read holds the
/// protocol to a string and decides nothing from it.
#[test]
fn protocol_and_validation_metadata_leave_the_entry_s_state_alone() {
    let hop = Ipv4Addr::new(10, 0, 1, 9);
    let mac = [0x0a, 0, 0, 0, 1, 9];
    let own = || Entry::at("10.0.1.9").lladdr("0a:00:00:00:01:09");
    for entry in [
        own().state("PERMANENT").protocol("4"),
        own().state("REACHABLE").protocol("42"),
        own().flag("extern_valid").state("PERMANENT").protocol("4"),
    ] {
        let entry = &entry.line();
        let (fixture, kernel, eni) = resolving(entry);
        assert_eq!(
            fixture.host.next_hops(&kernel, &eni, &[hop]),
            Ok(vec![(hop, mac)]),
            "{entry:?}"
        );
        assert!(kernel.solicits.borrow().is_empty(), "{entry:?}");
    }
    let stale = Entry::at("10.0.1.9").lladdr("0a:00:00:00:01:08");
    let (fixture, kernel, eni) = resolving(&stale.state("STALE").protocol("4").line());
    kernel.answers.borrow_mut().insert(hop, "0a:00:00:00:01:09");
    assert_eq!(
        fixture.host.next_hops(&kernel, &eni, &[hop]),
        Ok(vec![(hop, mac)]),
        "a stale entry is solicited afresh"
    );
    assert_eq!(kernel.solicits.borrow()[..], ["10.0.1.9 dev ens6"]);
    let unnamed = own()
        .state("REACHABLE")
        .line()
        .replace("}\n", ",\"protocol\":null}\n");
    let (fixture, kernel, eni) = resolving(&unnamed);
    assert_eq!(
        fixture.host.next_hops(&kernel, &eni, &[hop]),
        Err(EniError::Unverifiable("neighbors")),
        "a `protocol` that holds no name"
    );
    assert!(kernel.solicits.borrow().is_empty());
}

/// Metadata that counts the requests sent and the most in flight at once,
/// each request held 20 ms so a round's requests overlap.
struct Concurrent {
    inner: FakeMetadata,
    sent: std::sync::atomic::AtomicUsize,
    active: std::sync::atomic::AtomicUsize,
    peak: std::sync::atomic::AtomicUsize,
}

impl Concurrent {
    fn new(inner: FakeMetadata) -> Self {
        Self {
            inner,
            sent: 0.into(),
            active: 0.into(),
            peak: 0.into(),
        }
    }
}

impl super::metadata::Metadata for Concurrent {
    fn get(&self, path: &str) -> std::io::Result<String> {
        use std::sync::atomic::Ordering::SeqCst;
        self.sent.fetch_add(1, SeqCst);
        let now = self.active.fetch_add(1, SeqCst) + 1;
        self.peak.fetch_max(now, SeqCst);
        std::thread::sleep(Duration::from_millis(20));
        self.active.fetch_sub(1, SeqCst);
        self.inner.get(path)
    }
}

/// The fixture metadata with `extra` more interfaces listed after the two
/// it holds, each with its own ID.
fn listing_with(extra: usize) -> FakeMetadata {
    let metadata = FakeMetadata::new();
    {
        let mut paths = metadata.0.lock().unwrap();
        let base = "network/interfaces/macs/";
        let mut listing = paths.get(base).unwrap().clone();
        for index in 0..extra {
            let mac = format!("0a:66:00:00:00:{index:02x}");
            listing.push_str(&format!("{mac}/\n"));
            paths.insert(
                format!("{base}{mac}/interface-id"),
                format!("eni-0{index:016x}"),
            );
        }
        paths.insert(base.into(), listing);
    }
    metadata
}

#[test]
fn ib_metadata_envelope_oversized_listing_refuses_before_any_request_for_it() {
    use std::sync::atomic::Ordering::SeqCst;
    let fixture = Fixture::new(512);
    let at_cap = Concurrent::new(listing_with(LISTING_LIMIT - 2));
    let (_, (), seen) = fixture
        .host
        .resolve_eni_while(&SysfsKernel, &at_cap, ENI, None, |_| ())
        .unwrap();
    assert_eq!(at_cap.sent.load(SeqCst), 1 + LISTING_LIMIT + 5);
    let again = Concurrent::new(listing_with(LISTING_LIMIT - 2));
    fixture
        .host
        .resolve_eni_while(&SysfsKernel, &again, ENI, Some(&seen), |_| ())
        .unwrap();
    assert_eq!(again.sent.load(SeqCst), 1 + LISTING_LIMIT + 5);
    assert!(again.peak.load(SeqCst) > 1);
    let over = Concurrent::new(listing_with(LISTING_LIMIT - 1));
    assert_eq!(
        fixture
            .host
            .resolve_eni_while(&SysfsKernel, &over, ENI, None, |_| ()),
        Err(EniError::Limit("listing"))
    );
    assert_eq!(over.sent.load(SeqCst), 1);
}

#[test]
fn a_listing_past_32_interfaces_resolves_with_bounded_requests_in_flight() {
    use std::sync::atomic::Ordering::SeqCst;
    let fixture = Fixture::new(512);
    let first = Concurrent::new(listing_with(78));
    let (eni, (), seen) = fixture
        .host
        .resolve_eni_while(&SysfsKernel, &first, ENI, None, |_| ())
        .unwrap();
    assert_eq!(eni.id, ENI);
    assert_eq!(first.sent.load(SeqCst), 1 + 80 + 5);
    let peak = first.peak.load(SeqCst);
    assert!(peak <= 1 + 32 + 5, "{peak}");
    let again = Concurrent::new(listing_with(78));
    let (eni, (), _) = fixture
        .host
        .resolve_eni_while(&SysfsKernel, &again, ENI, Some(&seen), |_| ())
        .unwrap();
    assert_eq!(eni.id, ENI);
    assert_eq!(again.sent.load(SeqCst), 1 + 80 + 5);
    let peak = again.peak.load(SeqCst);
    assert!(peak > 1 && peak <= 1 + 32 + 5, "{peak}");
}

/// A prefetched sighting one past `LISTING_LIMIT` refuses with
/// `Limit("listing")` before issuing a request. Fresh ID and field requests
/// revalidate a sighting at the cap when its listing has changed.
#[test]
fn ib_metadata_envelope_stale_prefetched_sighting() {
    use std::sync::atomic::Ordering::SeqCst;
    let fixture = Fixture::new(512);
    let macs: Vec<[u8; 6]> = (0..=LISTING_LIMIT)
        .map(|index| [0x0a, 0x66, 0, 0, 0, u8::try_from(index).unwrap()])
        .collect();
    let mac = super::eni::parse_mac(super::fixture::ENI_MAC).unwrap();
    let stale = super::eni::Sighting::new(macs.clone(), mac);
    let metadata = Concurrent::new(FakeMetadata::new());
    assert_eq!(
        fixture
            .host
            .resolve_eni_while(&SysfsKernel, &metadata, ENI, Some(&stale), |_| ()),
        Err(EniError::Limit("listing"))
    );
    assert_eq!(metadata.sent.load(SeqCst), 0);
    let changed = super::eni::Sighting::new(macs[..LISTING_LIMIT].to_vec(), mac);
    let metadata = Concurrent::new(FakeMetadata::new());
    let (eni, (), seen) = fixture
        .host
        .resolve_eni_while(&SysfsKernel, &metadata, ENI, Some(&changed), |_| ())
        .unwrap();
    assert_eq!(eni.id, ENI);
    assert_eq!(metadata.sent.load(SeqCst), 1 + LISTING_LIMIT + 5 + 2 + 5);
    assert_ne!(seen, changed);
}

/// A request whose thread fails to start fails only its own path: the
/// resolution names that field's path, and the same metadata resolves
/// once every thread starts.
#[test]
fn ib_metadata_envelope_failed_thread_start() {
    let fixture = Fixture::new(512);
    let path = format!(
        "network/interfaces/macs/{}/subnet-id",
        super::fixture::ENI_MAC
    );
    super::eni::UNSTARTABLE.with_borrow_mut(|unstartable| *unstartable = Some(path.clone()));
    let refused = fixture.host.resolve_eni(&FakeMetadata::new(), ENI);
    super::eni::UNSTARTABLE.with_borrow_mut(|unstartable| *unstartable = None);
    assert_eq!(refused, Err(EniError::Metadata(path)));
    assert!(fixture.host.resolve_eni(&FakeMetadata::new(), ENI).is_ok());
}

/// A resolution whose round of requests ends past the 15-second deadline
/// on the kernel's clock refuses with `Limit("deadline")`; one that ends
/// at the deadline resolves.
#[test]
fn a_resolution_past_its_deadline_refuses() {
    let fixture = Fixture::new(512);
    for (wait, resolved) in [(15, true), (16, false)] {
        let kernel = FakeKernel::new(&fixture.host);
        let result =
            fixture
                .host
                .resolve_eni_while(&kernel, &FakeMetadata::new(), ENI, None, |_| {
                    kernel.settle(Duration::from_secs(wait))
                });
        match resolved {
            true => assert!(result.is_ok(), "{result:?}"),
            false => assert_eq!(result.err(), Some(EniError::Limit("deadline"))),
        }
    }
}

/// A clock the request threads advance: `now` is its start plus the
/// seconds metadata requests have added.
struct SharedClock {
    start: std::time::Instant,
    seconds: std::sync::atomic::AtomicU64,
}

impl Kernel for SharedClock {
    fn write(&self, _: &std::path::Path, _: &str) -> std::io::Result<()> {
        unreachable!("resolution writes nothing")
    }

    fn start<'k>(
        &'k self,
        _: &str,
        _: &[&str],
    ) -> std::io::Result<Box<dyn super::host::Started + 'k>> {
        unreachable!("resolution starts no tool")
    }

    fn start_settled_listing<'k>(
        &'k self,
        _: &str,
        _: &[&str],
        _: Option<Box<Census<'k>>>,
    ) -> std::io::Result<Box<dyn super::host::Started + 'k>> {
        unreachable!(
            "Kernel::start_settled_listing: resolution starts no tool, so it reads no listing"
        )
    }

    fn solicit(&self, _: &str, _: Ipv4Addr) -> std::io::Result<()> {
        unreachable!("resolution solicits no neighbor")
    }

    fn settle(&self, _: Duration) {}

    fn now(&self) -> std::time::Instant {
        self.start + Duration::from_secs(self.seconds.load(std::sync::atomic::Ordering::SeqCst))
    }

    fn open_group(&self, _: &std::path::Path) -> std::io::Result<fs::File> {
        unreachable!("resolution opens no group")
    }

    fn group_status(&self, _: &fs::File) -> std::io::Result<u32> {
        unreachable!("resolution queries no group")
    }

    fn open_device(&self, _: &std::path::Path, _: bool) -> std::io::Result<fs::File> {
        unreachable!("resolution opens no block device")
    }

    fn device_geometry(&self, _: &fs::File) -> std::io::Result<(u32, u64)> {
        unreachable!("resolution reads no block device")
    }

    fn block_size(&self, _: &fs::File) -> std::io::Result<u32> {
        unreachable!("resolution reads no block device")
    }

    fn set_block_size(&self, _: &fs::File, _: u32) -> std::io::Result<()> {
        unreachable!("resolution sets no block size")
    }

    fn sync_device(&self, _: &fs::File) -> std::io::Result<()> {
        unreachable!("resolution syncs no block device")
    }
}

/// Metadata whose request for `slow` advances `clock` by 16 seconds.
struct Slow<'c> {
    inner: FakeMetadata,
    clock: &'c SharedClock,
    slow: String,
    sent: std::sync::atomic::AtomicUsize,
}

impl super::metadata::Metadata for Slow<'_> {
    fn get(&self, path: &str) -> std::io::Result<String> {
        use std::sync::atomic::Ordering::SeqCst;
        self.sent.fetch_add(1, SeqCst);
        if path == self.slow {
            self.clock.seconds.fetch_add(16, SeqCst);
        }
        self.inner.get(path)
    }
}

/// Each round's deadline check refuses the resolution before the next
/// round starts: a slow listing round sends no ID request, a slow ID round
/// no field request, and a slow field round refuses after its fields.
#[test]
fn every_request_round_checks_the_discovery_deadline() {
    let fixture = Fixture::new(512);
    let base = "network/interfaces/macs/";
    let mac = super::fixture::ENI_MAC;
    for (slow, sent) in [
        (base.to_owned(), 1),
        (format!("{base}{mac}/interface-id"), 1 + 2),
        (format!("{base}{mac}/subnet-id"), 1 + 2 + 5),
    ] {
        let clock = SharedClock {
            start: std::time::Instant::now(),
            seconds: 0.into(),
        };
        let metadata = Slow {
            inner: FakeMetadata::new(),
            clock: &clock,
            slow: slow.clone(),
            sent: 0.into(),
        };
        let refused = fixture
            .host
            .resolve_eni_while(&clock, &metadata, ENI, None, |_| ());
        assert_eq!(refused.err(), Some(EniError::Limit("deadline")), "{slow}");
        assert_eq!(
            metadata.sent.load(std::sync::atomic::Ordering::SeqCst),
            sent,
            "{slow}"
        );
    }
}

/// The network and prefix `address/prefix` admits under the shared rule,
/// computed in `u64`: prefixes 1 through 30, the address masked to its
/// top `prefix` bits.
fn admitted(address: Ipv4Addr, prefix: u32) -> Option<(Ipv4Addr, u8)> {
    (1..=30).contains(&prefix).then(|| {
        let size = 1u64 << (32 - prefix);
        let network = u64::from(u32::from(address)) / size * size;
        (Ipv4Addr::from(network as u32), prefix as u8)
    })
}

/// Every `u8` prefix resolves as the shared rule admits: 1 through 30 give
/// the masked network, and every other prefix, `/0`, `/31` and `/32`
/// included, refuses the resolution at the CIDR field.
#[test]
fn ib_cidr_admission_every_prefix_resolves_under_the_shared_rule() {
    let fixture = Fixture::new(512);
    let address = Ipv4Addr::new(10, 0, 1, 7);
    let path = format!(
        "network/interfaces/macs/{}/subnet-ipv4-cidr-block",
        super::fixture::ENI_MAC
    );
    for prefix in 0..=255u32 {
        let metadata = FakeMetadata::new();
        metadata
            .0
            .lock()
            .unwrap()
            .insert(path.clone(), format!("{address}/{prefix}"));
        let resolved = fixture.host.resolve_eni(&metadata, ENI).map(|eni| eni.cidr);
        match admitted(address, prefix) {
            Some(cidr) => assert_eq!(resolved, Ok(cidr), "/{prefix}"),
            None => assert_eq!(
                resolved,
                Err(EniError::Attribute("subnet-ipv4-cidr-block")),
                "/{prefix}"
            ),
        }
    }
}

/// Malformed CIDR text refuses at the shared parser and at the resolver's
/// CIDR field: no prefix, an empty, signed, spaced or non-decimal prefix,
/// an extra field, or a malformed address.
#[test]
fn ib_cidr_admission_malformed_text_refuses() {
    let fixture = Fixture::new(512);
    let path = format!(
        "network/interfaces/macs/{}/subnet-ipv4-cidr-block",
        super::fixture::ENI_MAC
    );
    for text in MALFORMED_CIDRS {
        assert_eq!(super::eni::parse_cidr(text), None, "{text:?}");
        let metadata = FakeMetadata::new();
        metadata
            .0
            .lock()
            .unwrap()
            .insert(path.clone(), text.to_owned());
        assert_eq!(
            fixture.host.resolve_eni(&metadata, ENI).map(|eni| eni.cidr),
            Err(EniError::Attribute("subnet-ipv4-cidr-block")),
            "{text:?}"
        );
    }
}

/// The metadata's one address for the ENI is an address the ENI can hold in its subnet: one inside the subnet
/// that is none of the unspecified address, a loopback address, a multicast address and the limited broadcast
/// address. `0.0.0.0` lies in `0.0.0.0/24`, `233.252.0.1` in `233.252.0.0/24`, `127.0.0.1`, a loopback
/// address, in `127.0.0.0/8` and `255.255.255.255`, the limited broadcast address, in `255.255.255.0/24`, so a
/// resolution that holds the address to its subnet alone admits all four; `198.51.100.5` is of none of the
/// four classes and lies outside `192.0.2.0/24`, so a resolution that holds the address to the four classes
/// alone admits it. Each refuses the resolution at the
/// address field. `192.0.2.5` in `192.0.2.0/24` resolves with that address and subnet, and so do that subnet's
/// network address `192.0.2.0` and its broadcast address `192.0.2.255`: the rule does not refuse an address for
/// being one of the two.
#[test]
fn a_metadata_address_that_is_unspecified_multicast_or_outside_its_subnet_refuses_the_resolution() {
    let fixture = Fixture::new(512);
    let field = |name: &str| format!("network/interfaces/macs/{}/{name}", super::fixture::ENI_MAC);
    let subnet = (Ipv4Addr::new(192, 0, 2, 0), 24);
    let rows = [
        ("0.0.0.0", "0.0.0.0/24", None),
        ("233.252.0.1", "233.252.0.0/24", None),
        ("198.51.100.5", "192.0.2.0/24", None),
        ("127.0.0.1", "127.0.0.0/8", None),
        ("255.255.255.255", "255.255.255.0/24", None),
        (
            "192.0.2.5",
            "192.0.2.0/24",
            Some(Ipv4Addr::new(192, 0, 2, 5)),
        ),
        (
            "192.0.2.0",
            "192.0.2.0/24",
            Some(Ipv4Addr::new(192, 0, 2, 0)),
        ),
        (
            "192.0.2.255",
            "192.0.2.0/24",
            Some(Ipv4Addr::new(192, 0, 2, 255)),
        ),
    ];
    let mut wrong = Vec::new();
    for (address, cidr, admitted) in rows {
        let metadata = FakeMetadata::new();
        metadata.0.lock().unwrap().extend([
            (field("local-ipv4s"), address.to_owned()),
            (field("subnet-ipv4-cidr-block"), cidr.to_owned()),
        ]);
        let resolved = fixture
            .host
            .resolve_eni(&metadata, ENI)
            .map(|eni| (eni.ipv4, eni.cidr));
        let expected = admitted
            .map(|address| (address, subnet))
            .ok_or(EniError::Attribute("local-ipv4s"));
        if resolved != expected {
            wrong.push(format!("{address} in {cidr}: {resolved:?}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "(the address in its CIDR: the resolution's answer) {wrong:#?}"
    );
}

/// CIDR strings both entry points refuse.
pub(super) const MALFORMED_CIDRS: [&str; 13] = [
    "10.0.1.0",
    "10.0.1.0/",
    "/24",
    "10.0.1/24",
    "10.0.1.0/24/1",
    "10.0.1.0//24",
    "10.0/1.0/24",
    "10.0.1.0/+24",
    "10.0.1.0/ 24",
    "x/24",
    "10.0.1.256/24",
    "10.0.1.0/-1",
    "10.0.1.0/0x18",
];

/// For every admitted prefix, the addresses either side of the subnet's
/// first and last are inside or outside it as `u64` arithmetic says: an
/// address inside is its own next hop, one outside goes through the
/// router, the network address plus one.
#[test]
fn ib_cidr_admission_membership_boundaries_hold_for_every_prefix() {
    for prefix in 1..=30u32 {
        let base = Ipv4Addr::new(172, 31, 200, 77);
        let (network, length) = admitted(base, prefix).unwrap();
        assert_eq!(
            super::eni::parse_cidr(&format!("{base}/{prefix}")),
            Some((network, length))
        );
        let start = u64::from(u32::from(network));
        let end = start + (1u64 << (32 - prefix));
        let router = Ipv4Addr::from(start as u32 + 1);
        for probe in [start.wrapping_sub(1), start, start + 1, end - 1, end] {
            let Ok(ip) = u32::try_from(probe).map(Ipv4Addr::from) else {
                continue;
            };
            let inside = (start..end).contains(&probe);
            let hop = next_hop((network, length), ip);
            assert_eq!(hop, if inside { ip } else { router }, "{ip} in /{prefix}");
        }
    }
}

/// A request batch that ends past the discovery deadline refuses the
/// resolution before the next batch starts, so the refusal comes after the
/// listing and the first batch of 38 ID requests.
#[test]
fn every_request_batch_checks_the_discovery_deadline() {
    let fixture = Fixture::new(512);
    let clock = SharedClock {
        start: std::time::Instant::now(),
        seconds: 0.into(),
    };
    let metadata = Slow {
        inner: listing_with(78),
        clock: &clock,
        slow: "network/interfaces/macs/0a:00:00:00:00:01/interface-id".to_owned(),
        sent: 0.into(),
    };
    let refused = fixture
        .host
        .resolve_eni_while(&clock, &metadata, ENI, None, |_| ());
    assert_eq!(refused.err(), Some(EniError::Limit("deadline")));
    assert_eq!(
        metadata.sent.load(std::sync::atomic::Ordering::SeqCst),
        1 + 38
    );
}

/// The ENI's permanent MAC must name exactly one network device, and a device whose `address` cannot be read may carry that MAC, so the resolution refuses with `Unverifiable("class/net")` rather than take the one readable match. An entry of `class/net` that is no device directory, as the bonding driver's `bonding_masters` file is, refuses nothing. The premises are that the second device, while readable, is a duplicate, and that its address then fails to read.
#[test]
fn a_network_device_whose_address_cannot_be_read_refuses_the_resolution() {
    let fixture = Fixture::new(512);
    let metadata = FakeMetadata::new();
    fixture.file("sys/class/net/bonding_masters", "\n");
    assert!(
        fixture.host.resolve_eni(&metadata, ENI).is_ok(),
        "sibling: an entry that is no device directory refuses nothing"
    );
    fixture.netdev("ens7", "0000:00:07.0", "0A:11:22:33:44:55", 0x1003);
    assert_eq!(
        fixture.host.resolve_eni(&metadata, ENI).map(drop),
        Err(EniError::Duplicate),
        "premise: the second device carries the ENI's MAC"
    );
    // A directory in the attribute's place fails the read for every user, root included.
    let address = fixture.root.join("sys/class/net/ens7/address");
    fs::remove_file(&address).unwrap();
    fs::create_dir(&address).unwrap();
    assert!(
        fs::read(&address).is_err(),
        "premise: the address cannot be read"
    );
    assert_eq!(
        fixture.host.resolve_eni(&metadata, ENI).map(drop),
        Err(EniError::Unverifiable("class/net"))
    );
}

/// The permanent MAC must name exactly one network device, so a
/// second device carrying it, as a VLAN on the ENI's device does, refuses the
/// resolution: `Duplicate` under a name the list can hold, and
/// `Unverifiable` under a name outside UTF-8, which the list cannot hold and
/// must not leave out. A device with such a name and another MAC changes
/// nothing.
#[test]
fn a_second_device_carrying_the_mac_refuses_whatever_its_name() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let resolved = |name: &[u8], address: &str| {
        let fixture = Fixture::new(512);
        let upper = fixture
            .host
            .sys
            .join("class/net")
            .join(OsStr::from_bytes(name));
        fs::create_dir_all(&upper).unwrap();
        fs::write(upper.join("address"), address).unwrap();
        fixture
            .host
            .resolve_eni(&FakeMetadata::new(), ENI)
            .map(|eni| eni.netdev)
    };
    assert_eq!(
        resolved(b"ens6.5", "0a:11:22:33:44:55\n"),
        Err(EniError::Duplicate)
    );
    assert_eq!(
        resolved(b"ens6.\xff", "0a:11:22:33:44:55\n"),
        Err(EniError::Unverifiable("class/net"))
    );
    assert_eq!(
        resolved(b"ens6.\xff", "0a:11:22:33:44:56\n"),
        Ok("ens6".to_owned())
    );
}

/// The judgment of a next hop read from the one neighbor entry `entry`, whose `lladdr` is `mac`. The bind
/// records a next hop's MAC only from an entry the kernel reports `REACHABLE`, or from a `PERMANENT` entry the
/// deployment trusts as configuration (`bind/mod.rs`); `Host::next_hops`: "The MAC of the next hop toward each of `peers`, from the
/// kernel's neighbor entries on the ENI's device". A resolution therefore gives the entry's own `lladdr` or an error.
fn judge_mac_of_the_entry(
    entry: &str,
    mac: [u8; 6],
    hops: &Result<Vec<(Ipv4Addr, [u8; 6])>, EniError>,
) {
    let hop = Ipv4Addr::new(10, 0, 1, 9);
    assert!(
        matches!(hops, Ok(found) if found[..] == [(hop, mac)]) || hops.is_err(),
        "a next hop's MAC is its entry's lladdr or the hop is refused: {entry:?} gave {hops:?}"
    );
}

/// `ip` prints a neighbor entry's protocol as one string, the member `protocol`: its number under `-N`, and its
/// `rt_protos` name, with the name's bytes as they stand, without it. The words `lladdr` and a MAC behind a space
/// outside ASCII in such a name are part of that string: the hop resolves with the entry's own `lladdr`
/// and never takes the MAC the name spells ([`judge_mac_of_the_entry`]).
#[test]
fn a_neighbor_protocol_name_holding_a_space_outside_ascii_gives_no_mac() {
    let hop = Ipv4Addr::new(10, 0, 1, 9);
    let mac = [0x0a, 0, 0, 0, 1, 9];
    for state in ["REACHABLE", "PERMANENT"] {
        for space in ['\u{a0}', '\u{85}', '\u{2003}', '\u{3000}'] {
            let name = format!("x{space}lladdr{space}02:00:00:00:00:99");
            let entry = Entry::at("10.0.1.9").lladdr("0a:00:00:00:01:09");
            let entry = entry.state(state).protocol(&name).line();
            let (fixture, kernel, eni) = resolving(&entry);
            let hops = fixture.host.next_hops(&kernel, &eni, &[hop]);
            judge_mac_of_the_entry(&entry, mac, &hops);
            assert_eq!(hops, Ok(vec![(hop, mac)]), "{entry:?}");
        }
    }
}

/// The same alias on the state: an entry the kernel holds in state `NONE`, for which `ip` prints no `state`
/// member, under a protocol named `x<U+00A0>REACHABLE`. The kernel reports no `REACHABLE` entry, so the hop is not
/// resolved from it at once; with no answer to the solicitations the resolution ends `NextHop`.
#[test]
fn a_neighbor_protocol_name_holding_a_state_word_gives_no_state() {
    let hop = Ipv4Addr::new(10, 0, 1, 9);
    for space in ['\u{a0}', '\u{85}', '\u{2003}', '\u{3000}'] {
        let name = format!("x{space}REACHABLE");
        let entry = Entry::at("10.0.1.9").lladdr("0a:00:00:00:01:09");
        let entry = entry.protocol(&name).line();
        let (fixture, kernel, eni) = resolving(&entry);
        assert_eq!(
            fixture.host.next_hops(&kernel, &eni, &[hop]),
            Err(EniError::NextHop(hop)),
            "{entry:?}"
        );
    }
}

/// The sibling without the fault: under a protocol of an ASCII name a `REACHABLE` or `PERMANENT` entry gives its
/// `lladdr`, and a `NONE` entry with no answer ends `NextHop`.
#[test]
fn a_neighbor_protocol_of_an_ascii_name_gives_the_entrys_mac_and_state() {
    let hop = Ipv4Addr::new(10, 0, 1, 9);
    let mac = [0x0a, 0, 0, 0, 1, 9];
    let own = || Entry::at("10.0.1.9").lladdr("0a:00:00:00:01:09");
    for state in ["REACHABLE", "PERMANENT"] {
        let entry = own().state(state).protocol("static").line();
        let (fixture, kernel, eni) = resolving(&entry);
        let hops = fixture.host.next_hops(&kernel, &eni, &[hop]);
        judge_mac_of_the_entry(&entry, mac, &hops);
        assert_eq!(hops, Ok(vec![(hop, mac)]), "{state}");
    }
    let (fixture, kernel, eni) = resolving(&own().protocol("static").line());
    assert_eq!(
        fixture.host.next_hops(&kernel, &eni, &[hop]),
        Err(EniError::NextHop(hop))
    );
}

/// The control: a resolution that gives the MAC a protocol name spells fails [`judge_mac_of_the_entry`].
#[test]
#[should_panic(expected = "a next hop's MAC is its entry's lladdr or the hop is refused")]
fn negative_control_a_mac_taken_from_a_protocol_name_fails_the_judgment() {
    let entry = Entry::at("10.0.1.9").lladdr("0a:00:00:00:01:09");
    let entry = entry.state("REACHABLE");
    judge_mac_of_the_entry(
        &entry
            .protocol("x\u{a0}lladdr\u{a0}02:00:00:00:00:99")
            .line(),
        [0x0a, 0, 0, 0, 1, 9],
        &Ok(vec![(Ipv4Addr::new(10, 0, 1, 9), [2, 0, 0, 0, 0, 0x99])]),
    );
}

/// Entries between the two devices of a listing that the wait falls inside: enough that no directory read returns both devices in one batch.
const LISTING_FILLERS: usize = 8192;

/// Whether one listing of a directory under `base` returns a directory that is renamed while the listing runs under neither name. The directory has the shape `resolve_beside_a_second_device` gives `class/net`: two directories with `fillers` files between them in the listing, and the later-listed one is renamed once the listing has returned the earlier one.
fn a_listing_misses_a_rename_inside_it(base: &Path, fillers: usize) -> bool {
    let dir = crate::scratch::own_dir(base, "listing-probe", 0o700);
    fs::create_dir(dir.join("ens7")).unwrap();
    for filler in 0..fillers {
        fs::write(dir.join(format!("filler{filler}")), "").unwrap();
    }
    fs::create_dir(dir.join("ens8")).unwrap();
    let names = |listing: fs::ReadDir| {
        listing.map(|entry| entry.unwrap().file_name().into_string().unwrap())
    };
    let later = names(fs::read_dir(&dir).unwrap())
        .filter(|name| name.starts_with("ens"))
        .last()
        .unwrap();
    let mut listing = names(fs::read_dir(&dir).unwrap());
    let earlier = listing.find(|name| name.starts_with("ens"));
    assert!(
        earlier.is_some() && earlier.as_ref() != Some(&later),
        "premise: the listing returns the other directory first"
    );
    fs::rename(dir.join(&later), dir.join("ens9")).unwrap();
    let missed = !listing.any(|name| name == later || name == "ens9");
    fs::remove_dir_all(&dir).unwrap();
    missed
}

/// What the second device does while the resolution waits between its listing of `class/net` and its read of that device's `address`.
#[derive(Clone, Copy, PartialEq)]
enum Meanwhile {
    /// It keeps its name.
    Stays,
    /// It takes the name `ens9`, as `ip link set ens7 name ens9` makes it.
    Renamed,
    /// It takes the name `ens9`, and a new device of another MAC takes the name it left.
    Replaced,
    /// It leaves the host, as `ip link delete` makes it.
    Removed,
}

/// Resolves the ENI once beside a second network device that carries the ENI's MAC until `meanwhile` says otherwise, and returns the result with what a resolution of the tree as the first one left it finds.
/// `class/net` lists a third device, of another MAC, ahead of the second. The read of that device's `address` waits in a FIFO, and the second device does `meanwhile` during the wait.
/// `fillers` entries that are no directories lie between the two in the listing, so with enough of them the wait falls inside the listing: the listing has returned the third device and has not yet read the entries that hold the second.
fn resolve_beside_a_second_device(
    meanwhile: Meanwhile,
    fillers: usize,
) -> [Result<(), EniError>; 2] {
    const OTHER_MAC: &str = "0A:11:22:33:44:66\n";
    let fixture = if fillers == 0 {
        Fixture::new(512)
    } else {
        // When a directory is renamed during a listing, the filesystem determines whether the listing shows
        // the old name, the new name, or neither.
        let base = tmpfs_or_temp_dir();
        assert!(
            a_listing_misses_a_rename_inside_it(&base, fillers),
            "premise: a listing under {} returns a directory renamed inside it under neither name",
            base.display()
        );
        Fixture::under(&base, 512)
    };
    let metadata = FakeMetadata::new();
    let class = fixture.host.sys.join("class/net");
    fixture.netdev("ens7", "0000:00:07.0", OTHER_MAC.trim(), 0x1003);
    for filler in 0..fillers {
        fs::write(class.join(format!("filler{filler}")), "").unwrap();
    }
    fixture.netdev("ens8", "0000:00:08.0", OTHER_MAC.trim(), 0x1003);
    let listed: Vec<String> = fs::read_dir(&class)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    let order: Vec<usize> = (0..listed.len())
        .filter(|&at| listed[at] == "ens7" || listed[at] == "ens8")
        .collect();
    let [waits, second] = order.as_slice() else {
        panic!("premise: the class lists the two added devices, not {order:?}");
    };
    assert!(
        second - waits > fillers,
        "premise: the listing holds the fillers between the two devices"
    );
    let (waits, second) = (&listed[*waits], &listed[*second]);
    fs::write(class.join(second).join("address"), "0A:11:22:33:44:55\n").unwrap();
    assert_eq!(
        fixture.host.resolve_eni(&metadata, ENI).map(drop),
        Err(EniError::Duplicate),
        "premise: the second device carries the ENI's MAC"
    );
    // The earlier-listed device's address becomes a FIFO for one read, and the staged file takes its place for the reads after it.
    let address = class.join(waits).join("address");
    let staged = fixture.root.join("staged-address");
    fs::rename(&address, &staged).unwrap();
    let path = std::ffi::CString::new(address.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: `path` is a NUL-terminated string that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
    let first = std::thread::scope(|scope| {
        scope.spawn(|| {
            // The open returns once the resolution has listed the class and opened this address.
            let mut fifo = fs::OpenOptions::new().write(true).open(&address).unwrap();
            match meanwhile {
                Meanwhile::Stays => {}
                Meanwhile::Renamed => fs::rename(class.join(second), class.join("ens9")).unwrap(),
                Meanwhile::Replaced => {
                    fs::rename(class.join(second), class.join("ens9")).unwrap();
                    fixture.netdev(second, "0000:00:09.0", OTHER_MAC.trim(), 0x1003);
                }
                Meanwhile::Removed => fs::remove_dir_all(class.join(second)).unwrap(),
            }
            fs::rename(&staged, &address).unwrap();
            std::io::Write::write_all(&mut fifo, OTHER_MAC.as_bytes()).unwrap();
        });
        fixture.host.resolve_eni(&metadata, ENI).map(drop)
    });
    assert_eq!(
        (class.join(second).is_dir(), class.join("ens9").is_dir()),
        (
            matches!(meanwhile, Meanwhile::Stays | Meanwhile::Replaced),
            matches!(meanwhile, Meanwhile::Renamed | Meanwhile::Replaced)
        ),
        "premise: the device did what the case names during the wait"
    );
    [first, fixture.host.resolve_eni(&metadata, ENI).map(drop)]
}

/// The ENI's permanent MAC must name exactly one network device, so a second device that carries the MAC throughout refuses the resolution although it is renamed between the listing of `class/net` and the read of its `address`. The resolution of the tree after the rename is the premise that the device still carries the MAC.
#[test]
fn a_second_device_renamed_during_the_resolution_refuses_it() {
    let [first, after] = resolve_beside_a_second_device(Meanwhile::Renamed, 0);
    assert_eq!(
        after,
        Err(EniError::Duplicate),
        "premise: the renamed device carries the ENI's MAC"
    );
    assert_eq!(
        first,
        Err(EniError::Duplicate),
        "the resolution took the ENI's device as the only one with its MAC"
    );
}

/// The ENI's permanent MAC must name exactly one network device, so a second device that carries the MAC throughout refuses the resolution although it is renamed between the listing of `class/net` and the read of its `address`, and a new device of another MAC takes its listed name before that read. No listed name then lacks an `address`. The resolution of the tree after the rename is the premise that the renamed device still carries the MAC.
#[test]
fn a_second_device_renamed_and_replaced_during_the_resolution_refuses_it() {
    let [first, after] = resolve_beside_a_second_device(Meanwhile::Replaced, 0);
    assert_eq!(
        after,
        Err(EniError::Duplicate),
        "premise: the renamed device carries the ENI's MAC"
    );
    assert_eq!(
        first,
        Err(EniError::Duplicate),
        "the resolution took the ENI's device as the only one with its MAC"
    );
}

/// The ENI's permanent MAC must name exactly one network device, so a second device that carries the MAC throughout refuses the resolution although it is renamed while `class/net` is being listed: after the listing returned its first entries and before it read the ones that hold the device. A listing that a rename overlaps can return the device under neither name, as a tmpfs and the kernel's sysfs both do on Linux 6.12, and then no listed name lacks an `address`. The resolution of the tree after the rename is the premise that the device still carries the MAC.
#[test]
fn a_second_device_renamed_during_the_listing_refuses_it() {
    let [first, after] = resolve_beside_a_second_device(Meanwhile::Renamed, LISTING_FILLERS);
    assert_eq!(
        after,
        Err(EniError::Duplicate),
        "premise: the renamed device carries the ENI's MAC"
    );
    assert_eq!(
        first,
        Err(EniError::Duplicate),
        "the resolution took the ENI's device as the only one with its MAC"
    );
}

/// The sibling without the rename: the same long listing, with the same wait in the same read, refuses.
#[test]
fn a_second_device_that_keeps_its_name_during_the_listing_refuses_it() {
    assert_eq!(
        resolve_beside_a_second_device(Meanwhile::Stays, LISTING_FILLERS),
        [Err(EniError::Duplicate), Err(EniError::Duplicate)]
    );
}

/// The sibling without the rename: the same tree, with the same wait in the same read, refuses.
#[test]
fn a_second_device_that_keeps_its_name_during_the_resolution_refuses_it() {
    assert_eq!(
        resolve_beside_a_second_device(Meanwhile::Stays, 0),
        [Err(EniError::Duplicate), Err(EniError::Duplicate)]
    );
}

/// A second device removed between the listing of `class/net` and the read of its `address` carries the MAC no longer, so the resolution lists the class again and resolves the ENI's device as the only match, as a resolution of the tree after the removal does.
#[test]
fn a_second_device_removed_during_the_resolution_leaves_the_eni_resolved() {
    assert_eq!(
        resolve_beside_a_second_device(Meanwhile::Removed, 0),
        [Ok(()), Ok(())]
    );
}

/// A name of `class/net` that two successive listings find with no `address` beneath it is no device that left the class, so it refuses nothing: the ENI's device stays the only match. The sibling is the same tree before the directory is added.
#[test]
fn a_listed_name_with_no_address_in_successive_listings_is_no_device() {
    let fixture = Fixture::new(512);
    let metadata = FakeMetadata::new();
    let resolved = fixture.host.resolve_eni(&metadata, ENI);
    assert!(
        resolved.is_ok(),
        "sibling: the tree without the directory resolves"
    );
    fs::create_dir(fixture.host.sys.join("class/net/ens7")).unwrap();
    assert_eq!(fixture.host.resolve_eni(&metadata, ENI), resolved);
}

/// One line of `proc/net/ipv6_route` for a route to `destination/prefix` through `device`.
fn v6_route_line(destination: &str, prefix: &str, device: &str) -> String {
    let zero = "0".repeat(32);
    format!(
        "{destination} {prefix} {zero} 00 {zero} 00000400 00000001 00000000 00000001 {device:>8}\n"
    )
}

/// A case of successive listings: the route table each returned, the census reads around each, and the answer
/// they should give.
type Listings<'a, T> = (&'a [&'a str], &'a [(u32, u32)], T);

/// The census reads of listings in turn, each given as the deletions before and after it, over two routes: a
/// deletion and re-add between the reads leave the route count as it was.
fn censuses(listings: &[(u32, u32)]) -> Vec<String> {
    listings
        .iter()
        .flat_map(|&(before, after)| [rt6_stats(2, before), rt6_stats(2, after)])
        .collect()
}

/// Six listings, each across a deletion.
const EVERY_LISTING_MOVED: [(u32, u32); 6] = [(0, 1), (1, 2), (2, 3), (3, 4), (4, 5), (5, 6)];

/// Makes `relative` hand each open for reading the next of `reads`, whole, then end of file: the file as the
/// kernel returned it to successive listings. Each read is its own pipe, renamed over the path once the reader
/// holds the pipe before it, so no read sees another's bytes. A read past the last finds a file of one unparsable
/// line. `reads` holds one read at the least: with none the pipe at the path would have no writer, and a reader
/// of it would wait with no end. No read is the text that stands behind the last ([`PAST_THE_LAST`]):
/// [`TableReads::left`] tells the end of a script by that text, and would count a script that held it short.
pub(super) fn table_reads(fixture: &Fixture, relative: &str, reads: &[&str]) -> TableReads {
    use std::io::Write as _;
    assert!(!reads.is_empty(), "premise: a script of one read or more");
    assert!(
        !reads.contains(&PAST_THE_LAST),
        "premise: no read of a script is the text that stands behind its last read"
    );
    let path = fixture.root.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fixture.routed6(&path);
    let staged = path.with_extension("next");
    let pipe_at = |at: &std::path::Path| {
        let name = std::ffi::CString::new(at.as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: `name` is a NUL-terminated path that lives across the call.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    };
    pipe_at(&staged);
    fs::rename(&staged, &path).unwrap();
    let reads: Vec<String> = reads.iter().map(|read| (*read).to_owned()).collect();
    let table = path.clone();
    let feeder = std::thread::spawn(move || {
        let last = reads.len() - 1;
        for (at, read) in reads.into_iter().enumerate() {
            // A blocking open returns once the reader has opened this pipe.
            let mut pipe = fs::OpenOptions::new().write(true).open(&path).unwrap();
            if at == last {
                fs::write(&staged, PAST_THE_LAST).unwrap();
            } else {
                pipe_at(&staged);
            }
            fs::rename(&staged, &path).unwrap();
            pipe.write_all(read.as_bytes()).unwrap();
        }
    });
    TableReads { feeder, table }
}

/// The reads [`table_reads`] hands out.
pub(super) struct TableReads {
    feeder: std::thread::JoinHandle<()>,
    table: std::path::PathBuf,
}

impl TableReads {
    /// Ends the reads and returns how many of them the code under test left untaken.
    pub(super) fn left(self) -> usize {
        let mut left = 0;
        while fs::read_to_string(&self.table).unwrap() != PAST_THE_LAST {
            left += 1;
        }
        self.feeder.join().unwrap();
        left
    }

    /// Ends the reads and asserts the code under test took each of them. A read past the last finds the file that
    /// stands behind them and is not counted, so this shows no upper bound of the reads.
    fn all_taken(self) {
        assert_eq!(self.left(), 0, "reads the code left untaken");
    }
}

/// What a read past the last of [`table_reads`] returns.
const PAST_THE_LAST: &str = "read past the last\n";

/// `proc/net/rt6_stats` holding `entries` routes after `discarded` deletions.
fn rt6_stats(entries: u32, discarded: u32) -> String {
    format!("0003 0002 0000 {entries:04x} 0000 0000 {discarded:04x}\n")
}

/// Reads of the IPv6 route table that lack the ENI's default route, as the kernel lists the table when another
/// route leaves between two `read` calls of it, are not believed once `rt6_stats` counts a deletion across the
/// listing, even when two consecutive listings agree, nor when only the tables' node count moved, nor when only
/// the third count moved, nor when only the sixth, as traffic moves each with no route deleted, nor alone under a
/// still census, as the kernel has given one; two agreeing listings under a still census refuse `Management`. The
/// third and the sixth count have a row each, in which that count alone moves, across the first listing: a compare
/// that left either one out would count that listing and take the two short listings, which agree. A
/// deletion across every listing refuses as unverifiable, and so does a table without its census.
#[test]
fn an_ipv6_default_route_a_listing_lost_to_a_deletion_still_refuses() {
    let fixture = Fixture::new(512);
    let metadata = FakeMetadata::new();
    let other = v6_route_line("20010db8000100000000000000000000", "40", "lo");
    let default = v6_route_line(&"0".repeat(32), "00", "ens6");
    let whole = format!("{other}{default}");
    let cases: [Listings<'_, EniError>; 4] = [
        // A listing lost the default route under a still census.
        (
            &[&other, &whole, &whole],
            &[(0, 0), (0, 0), (0, 0)],
            EniError::Management,
        ),
        // Two equal listings both lost the default route, each to a deletion between its reads.
        (
            &[&other, &other, &whole, &whole],
            &[(0, 1), (1, 2), (2, 2), (2, 2)],
            EniError::Management,
        ),
        (
            &[&other, &whole, &whole],
            &[(0, 1), (1, 1), (1, 1)],
            EniError::Management,
        ),
        (
            &[other.as_str(); 6],
            &EVERY_LISTING_MOVED,
            EniError::Unverifiable("ipv6_route"),
        ),
    ];
    for (at, (tables, listings, refusal)) in cases.into_iter().enumerate() {
        let censuses = censuses(listings);
        let census: Vec<&str> = censuses.iter().map(String::as_str).collect();
        let stats = table_reads(&fixture, "proc/thread-self/net/rt6_stats", &census);
        let table = table_reads(&fixture, "proc/thread-self/net/ipv6_route", tables);
        assert_eq!(
            fixture.host.resolve_eni(&metadata, ENI),
            Err(refusal),
            "case {at}"
        );
        table.all_taken();
        stats.all_taken();
    }
    let stats = table_reads(&fixture, "proc/thread-self/net/rt6_stats", &NODES_MOVED);
    let table = table_reads(
        &fixture,
        "proc/thread-self/net/ipv6_route",
        &[&other, &other, &whole, &whole],
    );
    assert_eq!(
        fixture.host.resolve_eni(&metadata, ENI),
        Err(EniError::Management),
        "a listing across a change to the tables' nodes"
    );
    table.all_taken();
    stats.all_taken();
    for (census, count) in [
        (&ALLOCATIONS_MOVED, "the third count"),
        (&LIVE_MOVED, "the sixth count"),
    ] {
        let stats = table_reads(&fixture, "proc/thread-self/net/rt6_stats", census);
        let table = table_reads(
            &fixture,
            "proc/thread-self/net/ipv6_route",
            &[&other, &other, &whole, &whole],
        );
        assert_eq!(
            fixture.host.resolve_eni(&metadata, ENI),
            Err(EniError::Management),
            "a listing across a change to {count} alone"
        );
        table.all_taken();
        stats.all_taken();
    }
    fixture.file("proc/thread-self/net/ipv6_route", &whole);
    fs::remove_file(fixture.root.join("proc/thread-self/net/rt6_stats")).unwrap();
    assert_eq!(
        fixture.host.resolve_eni(&metadata, ENI),
        Err(EniError::Unverifiable("ipv6_route"))
    );
    fixture.file("proc/thread-self/net/rt6_stats", "0001 0001 0000 0001\n");
    assert_eq!(
        fixture.host.resolve_eni(&metadata, ENI),
        Err(EniError::Unverifiable("ipv6_route"))
    );
}

/// The capture settles the IPv6 address table as it does the route table. A second link-local address of the ENI
/// that one listing lacks, as the kernel lists the table when another device's address in the same bucket leaves
/// between two `read` calls, still refuses: under a still census the next two listings show it, and listings across
/// a census that moved are not believed even when two agree. A healthy device whose one address a listing shows
/// twice, as an address that arrives in its bucket makes it, passes once two listings agree, and so does a table
/// that two listings under a still census agree lacks the second address. A change across every listing refuses as
/// unverifiable, and so does a table without its census. A capture that passes the address table reads the census
/// twice more, around the one answer the fake kernel gives for the IPv6 program, and four times behind that,
/// around its two listings of the kernel's route table, and the rows that pass script
/// those six reads still.
#[test]
fn a_second_link_local_address_a_listing_lost_to_a_deletion_still_refuses_the_capture() {
    let fixture = Fixture::new(512);
    let kernel = FakeKernel::new(&fixture.host);
    let line = |address: &str, device: &str| format!("{address} 03 40 20 80 {device:>8}\n");
    let other = "00000000000000000000000000000001 01 80 10 80       lo\n";
    let own = line(&format!("fe80{}5", "0".repeat(27)), "ens6");
    let second = line(&format!("fe80{}1", "0".repeat(27)), "ens6");
    let lost = format!("{other}{own}");
    let whole = format!("{other}{own}{second}");
    let twice = format!("{other}{own}{own}");
    const IPV6: Result<(), EniError> = Err(EniError::Unverifiable("ipv6"));
    const ADDRESSES: Result<(), EniError> = Err(EniError::Unverifiable("addresses"));
    // A capture in a namespace that holds an IPv6 address takes its IPv6 routes from `ip`, whose listings
    // it holds to the census: one that passes the address table reads the census ahead of the IPv6
    // program's answer and behind it, and around each of its two listings of the kernel's route table.
    let cases: [Listings<'_, Result<(), EniError>>; 6] = [
        (&[&lost, &whole, &whole], &[(0, 0), (0, 0), (0, 0)], IPV6),
        (
            &[&lost, &lost, &whole, &whole],
            &[(0, 1), (1, 2), (2, 2), (2, 2)],
            IPV6,
        ),
        (&[&lost, &whole, &whole], &[(0, 1), (1, 1), (1, 1)], IPV6),
        (
            &[&twice, &lost, &lost],
            &[(0, 1), (1, 1), (1, 1), (1, 1), (1, 1), (1, 1)],
            Ok(()),
        ),
        (
            &[&lost, &lost],
            &[(0, 0), (0, 0), (0, 0), (0, 0), (0, 0)],
            Ok(()),
        ),
        (&[lost.as_str(); 6], &EVERY_LISTING_MOVED, ADDRESSES),
    ];
    for (at, (tables, listings, answer)) in cases.into_iter().enumerate() {
        let censuses = censuses(listings);
        let census: Vec<&str> = censuses.iter().map(String::as_str).collect();
        let stats = table_reads(&fixture, "proc/thread-self/net/rt6_stats", &census);
        let table = table_reads(&fixture, "proc/thread-self/net/if_inet6", tables);
        assert_eq!(
            fixture.host.net_state(&kernel, "ens6").map(drop),
            answer,
            "case {at}"
        );
        table.all_taken();
        stats.all_taken();
    }
    let stats = table_reads(&fixture, "proc/thread-self/net/rt6_stats", &NODES_MOVED);
    let table = table_reads(
        &fixture,
        "proc/thread-self/net/if_inet6",
        &[&lost, &lost, &whole, &whole],
    );
    assert_eq!(
        fixture.host.net_state(&kernel, "ens6").map(drop),
        IPV6,
        "a listing across a change to the tables' nodes"
    );
    table.all_taken();
    stats.all_taken();
    fixture.file("proc/thread-self/net/if_inet6", &lost);
    fs::remove_file(fixture.root.join("proc/thread-self/net/rt6_stats")).unwrap();
    assert_eq!(fixture.host.net_state(&kernel, "ens6").map(drop), ADDRESSES);
}

/// A capture counts the listings of its IPv6 program only under a still route census, as it counts a listing of
/// the address table: the kernel resumes a listing of the IPv6 routes that spans several replies at the root once
/// the tree changed, and passes over a route that stood throughout where another left meanwhile, so two listings
/// that agree can both lack it. The address table settles in two listings under a still census. The fake kernel
/// then gives the IPv6 program's listings in one answer, and the capture reads the census ahead of that answer
/// and behind it. Across a deletion the census counts, which leaves the count of routes as it was, the answer
/// does not count and the fake has no second one: the capture refuses with `ip`. So it does where the census
/// cannot be read around the answer, here as a file of one line that holds no seven counts. Under a still census
/// the same answer passes, and the capture takes those two reads and four more, around its two listings of the
/// kernel's route table. A capture that gave its IPv6
/// program no census would pass the first two rows. The compare is the fake kernel's here; the case of
/// `interrupted_listing_tests.rs` that scripts the census holds the tool runner's own to each of the four counts
/// the census of the runs holds and to the three it leaves out, and a case of `tests/kernel_tools.rs` holds it to
/// each of the seven places of a reading.
#[test]
fn a_capture_counts_its_ipv6_listings_only_under_a_still_route_census() {
    let fixture = Fixture::new(512);
    let kernel = FakeKernel::new(&fixture.host);
    let addresses = format!(
        "00000000000000000000000000000001 01 80 10 80       lo\n\
         fe80{}5 03 40 20 80     ens6\n",
        "0".repeat(27)
    );
    const IP: Result<(), EniError> = Err(EniError::Unverifiable("ip"));
    // The census reads of a row, each pair around one listing or one answer, the capture's answer and
    // the row's name.
    type Row = (&'static [(u32, u32)], Result<(), EniError>, &'static str);
    let rows: [Row; 3] = [
        (
            &[(0, 0), (0, 0), (0, 1)],
            IP,
            "across a deletion the census counts",
        ),
        (&[(0, 0), (0, 0)], IP, "beside a census that cannot be read"),
        (
            &[(0, 0), (0, 0), (0, 0), (0, 0), (0, 0)],
            Ok(()),
            "under a still census",
        ),
    ];
    for (listings, answer, row) in rows {
        let censuses = censuses(listings);
        let census: Vec<&str> = censuses.iter().map(String::as_str).collect();
        let stats = table_reads(&fixture, "proc/thread-self/net/rt6_stats", &census);
        let table = table_reads(
            &fixture,
            "proc/thread-self/net/if_inet6",
            &[&addresses, &addresses],
        );
        assert_eq!(
            fixture.host.net_state(&kernel, "ens6").map(drop),
            answer,
            "the IPv6 program's one answer {row}"
        );
        table.all_taken();
        stats.all_taken();
    }
}

/// A capture judges the mounts over the route census ahead of each reading's open. A mount that covers
/// `rt6_stats` from the IPv6 program's run on, behind the reading its feed took, refuses the capture with `ip`:
/// the file behind such a mount holds counts that are not the kernel's, here the same still counts, which a
/// capture that judged the mounts at its first reading alone would take. The census is the fixture's file of
/// still counts, under a watch of its opens. The readings ahead of the mount open it, the four around the two
/// listings of the address table and the one the IPv6 program's feed takes, and the step that places the mount
/// reads those opens off the watch. Behind the mount the covered census stays unopened: the watch shows no open,
/// where a capture that opened the census ahead of its judgment of the mounts would show one, whether or not it
/// read the file, and refuse with the same word. The same change with the mount at another path passes, and the
/// watch shows the open of the reading behind the run.
#[test]
fn a_mount_over_the_route_census_behind_its_first_reading_refuses_the_capture() {
    const MOUNTS: &str = "/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\n";
    let addresses = format!(
        "00000000000000000000000000000001 01 80 10 80       lo\n\
         fe80{}5 03 40 20 80     ens6\n",
        "0".repeat(27)
    );
    for (over, answer, opened) in [
        (
            "/proc/self/net/rt6_stats",
            Err(EniError::Unverifiable("ip")),
            false,
        ),
        ("/proc/self/net/other", Ok(()), true),
    ] {
        let fixture = Fixture::new(512);
        let kernel = FakeKernel::new(&fixture.host);
        fixture.mounts(MOUNTS);
        fixture.file("proc/thread-self/net/if_inet6", &addresses);
        let census = fixture.root.join("proc/thread-self/net/rt6_stats");
        let watch = std::rc::Rc::new(OpenWatch::on(&census));
        let ahead = std::rc::Rc::clone(&watch);
        let table = fixture.root.join("proc/thread-self/mountinfo");
        let mounted = mountinfo(&format!("{MOUNTS}tmpfs {over} tmpfs rw 0 0\n"), "/");
        let mount = Box::new(move || {
            assert!(
                ahead.opened(),
                "premise: the readings ahead of the mount open the census"
            );
            fs::write(table, mounted).unwrap();
        });
        kernel.during_run.replace(Some((READ6[1].into(), mount)));
        assert_eq!(
            fixture.host.net_state(&kernel, "ens6").map(drop),
            answer,
            "a mount at {over} placed while the IPv6 program runs"
        );
        assert!(
            kernel.during_run.borrow().is_none(),
            "premise: the mount at {over} was placed"
        );
        assert_eq!(
            watch.opened(),
            opened,
            "an open of the census behind a mount at {over}"
        );
    }
}

/// A mount that comes to cover the route census during a bind's capture and stays refuses the bind with
/// `ipv6_route`. The mount is placed as in the case above, while the capture's IPv6 program runs, so the capture
/// fails with `ip`. Behind its capture the bind checks the device's IPv6 routes, whose listings the same census
/// settles, finds the census covered, and reports that check ahead of the capture's answer: a bind that reported
/// its capture first would refuse with `ip`. The refused bind makes no driver write and leaves no record. With the
/// mount at another path the same bind succeeds, so the refusal is that of the covered census.
#[test]
fn a_mount_over_the_route_census_that_stays_refuses_the_bind_with_ipv6_route() {
    const MOUNTS: &str = "/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\n";
    let addresses = format!(
        "00000000000000000000000000000001 01 80 10 80       lo\n\
         fe80{}5 03 40 20 80     ens6\n",
        "0".repeat(27)
    );
    let refusal = format!("{:?}", BindError::Eni(EniError::Unverifiable("ipv6_route")));
    for (over, answer) in [
        ("/proc/self/net/rt6_stats", Err(refusal)),
        ("/proc/self/net/other", Ok(())),
    ] {
        let fixture = Fixture::new(4096);
        fixture.mounts(MOUNTS);
        fixture.file("proc/thread-self/net/if_inet6", &addresses);
        let binder = new_binder(&fixture);
        let table = fixture.root.join("proc/thread-self/mountinfo");
        let mounted = mountinfo(&format!("{MOUNTS}tmpfs {over} tmpfs rw 0 0\n"), "/");
        let mount = Box::new(move || fs::write(table, mounted).unwrap());
        (binder.kernel.during_run).replace(Some((READ6[1].into(), mount)));
        let bound = bind_eni(&binder, None, &FakeMetadata::new());
        let bound = bound.map(drop).map_err(|error| format!("{error:?}"));
        assert!(
            binder.kernel.during_run.borrow().is_none(),
            "premise: the mount at {over} was placed"
        );
        let refused = answer.is_err();
        assert_eq!(
            (
                bound,
                untouched(&binder),
                mappings_path(&fixture.state_dir()).exists()
            ),
            (answer, refused, !refused),
            "(the bind's answer, no driver write, a record) beside a mount at {over} that stays"
        );
    }
}

/// Census reads around four listings, as the kernel gave them around a listing that lost a route: the first moved
/// only `fib_nodes`, the route and deletion counts held, and the others moved nothing.
const NODES_MOVED: [&str; 8] = [
    "0034 001c 0001 001d 0000 0000 0319\n",
    "0036 001c 0001 001d 0000 0000 0319\n",
    "0036 001c 0001 001d 0000 0000 0319\n",
    "0036 001c 0001 001d 0000 0000 0319\n",
    "0036 001c 0001 001d 0000 0000 0319\n",
    "0036 001c 0001 001d 0000 0000 0319\n",
    "0036 001c 0001 001d 0000 0000 0319\n",
    "0036 001c 0001 001d 0000 0000 0319\n",
];

/// Census reads around four listings, the first across a count that traffic moves with no route deleted: the
/// third count alone moves across it, the kernel's allocations of destination entries. The others move nothing.
const ALLOCATIONS_MOVED: [&str; 8] = [
    "0036 001c 0001 001d 0000 0002 0319\n",
    "0036 001c 0002 001d 0000 0002 0319\n",
    "0036 001c 0002 001d 0000 0002 0319\n",
    "0036 001c 0002 001d 0000 0002 0319\n",
    "0036 001c 0002 001d 0000 0002 0319\n",
    "0036 001c 0002 001d 0000 0002 0319\n",
    "0036 001c 0002 001d 0000 0002 0319\n",
    "0036 001c 0002 001d 0000 0002 0319\n",
];

/// Census reads around four listings, the first across the other count that traffic moves with no route deleted:
/// the sixth count alone moves across it, the destination entries that live. The others move nothing.
const LIVE_MOVED: [&str; 8] = [
    "0036 001c 0001 001d 0000 0002 0319\n",
    "0036 001c 0001 001d 0000 0003 0319\n",
    "0036 001c 0001 001d 0000 0003 0319\n",
    "0036 001c 0001 001d 0000 0003 0319\n",
    "0036 001c 0001 001d 0000 0003 0319\n",
    "0036 001c 0001 001d 0000 0003 0319\n",
    "0036 001c 0001 001d 0000 0003 0319\n",
    "0036 001c 0001 001d 0000 0003 0319\n",
];

/// `ena_function` returns a pass over the device only when `proc/net/dev` lists its name after the route tables, so a host whose listing cannot be read refuses the resolution as `Unverifiable("route")`. The sibling is the same tree with its listing in place.
#[test]
fn a_host_without_a_device_listing_refuses_the_resolution() {
    let fixture = Fixture::new(512);
    let metadata = FakeMetadata::new();
    assert!(
        fixture.host.resolve_eni(&metadata, ENI).is_ok(),
        "sibling: the tree with its device listing resolves"
    );
    fs::remove_file(fixture.host.proc.join("thread-self/net/dev")).unwrap();
    assert_eq!(
        fixture.host.resolve_eni(&metadata, ENI).map(drop),
        Err(EniError::Unverifiable("route"))
    );
}

/// The device listing names a device whole. Where it lists a device whose
/// name is the ENI's name and a space outside ASCII in the place of the
/// ENI's name, the name the resolution searched for is gone, and the
/// resolution refuses as `Unverifiable("route")`, as it does where the
/// listing holds `ens9` in that place. The kernel pads a name with ASCII
/// spaces ahead of it. A read that trims every white space from a name
/// takes the other device for the ENI and returns the pass.
#[test]
fn a_device_listing_names_a_device_with_a_space_outside_ascii_whole() {
    let fixture = Fixture::new(512);
    let metadata = FakeMetadata::new();
    let listing = fixture.host.proc.join("thread-self/net/dev");
    let mut seen = Vec::new();
    let mut listed = "ens6";
    for name in ["ens6\u{2003}", "ens9", "ens6"] {
        rename_listed(&listing, listed, name);
        listed = name;
        seen.push(fixture.host.resolve_eni(&metadata, ENI).map(drop));
    }
    let gone = || Err(EniError::Unverifiable("route"));
    assert_eq!(
        seen,
        [gone(), gone(), Ok(())],
        "the resolution where the listing holds, in the ENI's place, its name and U+2003, \
         `ens9`, and its own name"
    );
}

/// Resolves the ENI, which carries the main IPv4 table's default route, once while the read of `proc/net/route` waits in a FIFO, and returns the result with what a resolution of the tree as the first one left it finds.
/// With `renamed`, the ENI's device takes the name `ens9` during the wait, as `ip link set ens6 name ens9` makes it, and the table the read then returns lists its routes under that name, as the kernel prints them.
fn resolve_a_managing_eni_beside_the_route_read(renamed: bool) -> [Result<(), EniError>; 2] {
    let fixture = Fixture::new(512);
    let metadata = FakeMetadata::new();
    let class = fixture.host.sys.join("class/net");
    let table = |name: &str| {
        format!("Iface\tDestination\tGateway\tFlags\n{name}\t00000000\t0101000A\t0003\n")
    };
    let route = fixture.root.join("proc/thread-self/net/route");
    fs::write(&route, table("ens6")).unwrap();
    assert_eq!(
        fixture.host.resolve_eni(&metadata, ENI).map(drop),
        Err(EniError::Management),
        "premise: the ENI carries the default route"
    );
    fs::remove_file(&route).unwrap();
    let path = std::ffi::CString::new(route.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: `path` is a NUL-terminated string that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
    let name = if renamed { "ens9" } else { "ens6" };
    let first = std::thread::scope(|scope| {
        scope.spawn(|| {
            // The open returns once the resolution has read the device's sysfs entries and opened the route table.
            let mut fifo = fs::OpenOptions::new().write(true).open(&route).unwrap();
            // A rename changes the device's name in the kernel first, where the route tables and `proc/net/dev`
            // read it; the sysfs entry and the uevent follow, after this resolution.
            if renamed {
                fs::write(
                    fixture.host.proc.join("thread-self/net/dev"),
                    format!(
                        "{NET_DEV_HEADER}{}{}",
                        net_dev_line("ens5"),
                        net_dev_line("ens9")
                    ),
                )
                .unwrap();
            }
            fs::remove_file(&route).unwrap();
            fs::write(&route, table(name)).unwrap();
            std::io::Write::write_all(&mut fifo, table(name).as_bytes()).unwrap();
        });
        fixture.host.resolve_eni(&metadata, ENI).map(drop)
    });
    if renamed {
        fs::rename(class.join("ens6"), class.join("ens9")).unwrap();
        fs::write(fixture.host.sys.join("kernel/uevent_seqnum"), "7066\n").unwrap();
    }
    assert_eq!(
        (class.join("ens6").is_dir(), class.join("ens9").is_dir()),
        (!renamed, renamed),
        "premise: the device did what the case names during the wait"
    );
    [first, fixture.host.resolve_eni(&metadata, ENI).map(drop)]
}

/// `ena_function` refuses a device that carries the default route, so an ENI that carries it throughout refuses the resolution although the kernel renames it between the read of its sysfs entries and the read of `proc/net/route`, and renames its sysfs entry and sends the uevent only after the resolution: `proc/net/dev` no longer lists the name the resolution searched for, on every pass. The resolution of the tree after the rename is the premise that the device still carries the route.
#[test]
fn an_eni_renamed_before_the_route_read_refuses_its_default_route() {
    let [first, after] = resolve_a_managing_eni_beside_the_route_read(true);
    assert_eq!(
        after,
        Err(EniError::Management),
        "premise: the renamed device carries the default route"
    );
    assert_eq!(
        first,
        Err(EniError::Unverifiable("route")),
        "the resolution read the route table under the name the device had left"
    );
}

/// `ena_function` returns a pass over the device only under a still uevent counter, so a host whose counter cannot be read refuses the resolution as `Unverifiable("route")`. The sibling is the same tree with its counter in place.
#[test]
fn a_host_without_a_uevent_counter_refuses_the_resolution() {
    let fixture = Fixture::new(512);
    let metadata = FakeMetadata::new();
    assert!(
        fixture.host.resolve_eni(&metadata, ENI).is_ok(),
        "sibling: the tree with its counter resolves"
    );
    fs::remove_file(fixture.host.sys.join("kernel/uevent_seqnum")).unwrap();
    assert_eq!(
        fixture.host.resolve_eni(&metadata, ENI).map(drop),
        Err(EniError::Unverifiable("route"))
    );
}

/// The sibling without the rename: the same tree, with the same wait in the same read, refuses.
#[test]
fn an_eni_that_keeps_its_name_before_the_route_read_refuses_its_default_route() {
    assert_eq!(
        resolve_a_managing_eni_beside_the_route_read(false),
        [Err(EniError::Management), Err(EniError::Management)]
    );
}

/// `if_inet6` of a device that holds a global IPv6 address beside its link-local one, as the kernel lists it while
/// the device's name is `name`.
fn a_global_address_under(name: &str) -> String {
    format!(
        "fe800000000000000000000000000005 03 40 20 80     {name}\n\
         26001f18000000000000000000000005 03 80 00 80     {name}\n"
    )
}

/// Reads the ENI's network state, the device holding a global IPv6 address beside its link-local one, once while the read of `proc/net/if_inet6` waits in a FIFO, and returns the result with what a read of the tree as the first one left it finds.
/// The read settles the table by two listings that agree, so each of its first two listings is its own FIFO and the wait is in the second.
/// With `renamed`, the device takes the name `ens9` during the first listing and takes `ens6` back before the second ends, as `ip link set ens6 name ens9` and its reverse make it, and both listings show its addresses under `ens9`, as the kernel prints them while the device holds that name. The fake `ip` prints the device's address listing and no IPv6 route, so the address table alone shows the global address.
fn net_state_beside_a_rename_during_the_address_read(renamed: bool) -> [Result<(), EniError>; 2] {
    let fixture = Fixture::new(512);
    let kernel = FakeKernel::new(&fixture.host);
    let class = fixture.host.sys.join("class/net");
    let table = a_global_address_under;
    let addresses = fixture.root.join("proc/thread-self/net/if_inet6");
    fs::write(&addresses, table("ens6")).unwrap();
    assert_eq!(
        fixture.host.net_state(&kernel, "ens6").map(drop),
        Err(EniError::Unverifiable("ipv6")),
        "premise: the device's global IPv6 address refuses"
    );
    fs::remove_file(&addresses).unwrap();
    // The route table of a host with IPv6, which the capture reads behind its programs.
    fixture.routed6(&addresses);
    let staged = addresses.with_extension("next");
    let pipe_at = |at: &std::path::Path| {
        let path = std::ffi::CString::new(at.as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: `path` is a NUL-terminated string that outlives the call.
        assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
    };
    pipe_at(&addresses);
    let name = if renamed { "ens9" } else { "ens6" };
    let first = std::thread::scope(|scope| {
        scope.spawn(|| {
            use std::io::Write as _;
            // The open returns once the read has taken the device's flags and MTU and opened the address table.
            let mut listing = fs::OpenOptions::new().write(true).open(&addresses).unwrap();
            let counter = fixture.host.sys.join("kernel/uevent_seqnum");
            if renamed {
                fs::rename(class.join("ens6"), class.join("ens9")).unwrap();
                // The kernel sends a uevent for each rename, which moves the host's uevent counter by one.
                fs::write(&counter, "7066\n").unwrap();
            }
            // The second listing's pipe takes the path before the first listing ends.
            pipe_at(&staged);
            fs::rename(&staged, &addresses).unwrap();
            listing.write_all(table(name).as_bytes()).unwrap();
            drop(listing);
            // The open returns once the read, or the drain below, has opened the second listing.
            let mut listing = fs::OpenOptions::new().write(true).open(&addresses).unwrap();
            fs::write(&staged, table("ens6")).unwrap();
            fs::rename(&staged, &addresses).unwrap();
            listing.write_all(table(name).as_bytes()).unwrap();
            if renamed {
                fs::rename(class.join("ens9"), class.join("ens6")).unwrap();
                fs::write(&counter, "7067\n").unwrap();
            }
        });
        let first = fixture.host.net_state(&kernel, "ens6").map(drop);
        // A read that took fewer than two listings leaves a pipe at the path; draining it ends the wait.
        while fs::read_to_string(&addresses).unwrap() != table("ens6") {}
        first
    });
    assert!(
        class.join("ens6").is_dir() && !class.join("ens9").exists(),
        "premise: the device holds its first name once the wait ends"
    );
    [first, fixture.host.net_state(&kernel, "ens6").map(drop)]
}

/// `net_state` refuses while the device holds an IPv6 address other than one link-local address, so a device that holds a global address throughout refuses although it is renamed away and back while its addresses are read. The address table lists the device under the name it has when the table is read, so the pass beside the rename cannot name the address; the host's uevent counter moved across it, so it counts for nothing, and the pass behind it finds the address under the device's own name and refuses `Unverifiable("ipv6")`. A capture that hands out the first pass's state gives one that lacks the address. The read of the tree after the rename is the premise that the device still holds the address.
#[test]
fn a_device_renamed_away_and_back_during_the_address_read_refuses_its_global_address() {
    let [first, after] = net_state_beside_a_rename_during_the_address_read(true);
    assert_eq!(
        after,
        Err(EniError::Unverifiable("ipv6")),
        "premise: the device holds its global address"
    );
    assert_eq!(
        first,
        Err(EniError::Unverifiable("ipv6")),
        "the read matched the address table by the name the device had left"
    );
}

/// A device that leaves its name and takes it back inside every pass refuses `Unverifiable("name")`, over the tables
/// of the case above. Each pass lists the address table twice. The first listing is answered behind the rename to
/// `ens9`, and the second is copied while the device still holds that name: it takes `ens6` back behind the copy and
/// ahead of the listing's end. So no pass finds the global address, and the eighth is the last. A capture that hands
/// out a pass whose count of uevents moved gives a state without the address, and one that makes its sixteen listings
/// in fewer passes reads the count fewer than eight times as it opens them.
#[test]
fn a_device_renamed_away_and_back_during_every_pass_is_refused_by_its_name() {
    let fixture = Rc::new(Fixture::new(512));
    let binder = Rc::new(new_binder(&fixture));
    let class = fixture.host.sys.join("class/net");
    let counter = fixture.host.sys.join("kernel/uevent_seqnum");
    let addresses = fixture.root.join("proc/thread-self/net/if_inet6");
    // The route table of a host with IPv6, which the capture reads behind its programs.
    fixture.routed6(&addresses);
    let renamed = |from: &str, to: &str, count: u64| {
        let (from, to, counter) = (class.join(from), class.join(to), counter.clone());
        move || {
            fs::rename(from, to).unwrap();
            fs::write(counter, format!("{count}\n")).unwrap();
        }
    };
    let listed = a_global_address_under("ens9");
    let steps = (0..10)
        .flat_map(|pass| {
            let count = 7065 + 2 * pass;
            let [away, back] = [("ens6", "ens9", 1), ("ens9", "ens6", 2)]
                .map(|(from, to, sent)| renamed(from, to, count + sent));
            [
                entering_task_tests::Step::at(&addresses, &listed, away),
                entering_task_tests::Step::behind(&addresses, &listed, back),
            ]
        })
        .collect();
    let (passes, begun) = uevents_inside(&fixture, &binder, 0);
    let read = || under(passes, || binder.host.net_state(&binder.kernel, "ens6"));
    assert_eq!(
        entering_task_tests::played(steps, read),
        (Err(EniError::Unverifiable("name")), 16),
        "(the state, the listings of the address table, two a pass)"
    );
    assert_eq!(
        begun.get(),
        8,
        "the passes that read the count as they open"
    );
}

/// `net_state` returns a state only under a still uevent counter, so a host whose counter cannot be read, or holds no number, refuses `Unverifiable("name")`. The sibling is the same tree with its counter in place.
#[test]
fn a_host_without_a_uevent_counter_refuses_the_network_state() {
    let fixture = Fixture::new(512);
    let kernel = FakeKernel::new(&fixture.host);
    let counter = fixture.host.sys.join("kernel/uevent_seqnum");
    assert!(
        fixture.host.net_state(&kernel, "ens6").is_ok(),
        "sibling: the tree with its counter passes"
    );
    fs::write(&counter, "many\n").unwrap();
    assert_eq!(
        fixture.host.net_state(&kernel, "ens6").map(drop),
        Err(EniError::Unverifiable("name"))
    );
    fs::remove_file(&counter).unwrap();
    assert_eq!(
        fixture.host.net_state(&kernel, "ens6").map(drop),
        Err(EniError::Unverifiable("name"))
    );
}

/// The sibling without the rename: the same tree, with the same wait in the same read, refuses.
#[test]
fn a_device_that_keeps_its_name_during_the_address_read_refuses_its_global_address() {
    assert_eq!(
        net_state_beside_a_rename_during_the_address_read(false),
        [
            Err(EniError::Unverifiable("ipv6")),
            Err(EniError::Unverifiable("ipv6"))
        ]
    );
}

/// The steps of one read of the ENI's network state that may make up to 40 passes, and the count of the passes it
/// began. Inside each of the first `moved` passes the host sends three uevents, as `unshare -Urn true` makes it,
/// while the pass's listing of the interface's IPv4 routes runs: behind the pass's first reading of the count of
/// uevents and ahead of its second one. A read with no bound on its passes ends at the first pass behind the 40.
pub(super) fn uevents_inside(
    fixture: &Rc<Fixture>,
    binder: &Rc<Binder<FakeKernel>>,
    moved: u32,
) -> (VecDeque<Step>, Rc<Cell<u32>>) {
    let begun = Rc::new(Cell::new(0));
    let steps = (0..40).map(|_| {
        let (fixture, binder) = (Rc::clone(fixture), Rc::clone(binder));
        let begun = Rc::clone(&begun);
        let act = move || {
            begun.set(begun.get() + 1);
            if begun.get() <= moved {
                let sent = Box::new(move || send_uevents(&fixture, 3));
                (binder.kernel.during_run).replace(Some((OWN_ROUTES.to_owned(), sent)));
            }
        };
        ("captureRead", Box::new(act) as Box<dyn FnOnce()>)
    });
    (steps.collect(), begun)
}

/// Makes `change` ahead of the pass `pass`, counted from one, of a read under `steps`, the steps of
/// [`uevents_inside`]: behind the pass before it, its closing reading of the count among it, and ahead of this
/// pass's opening one.
pub(super) fn ahead_of_pass(
    steps: &mut VecDeque<Step>,
    pass: usize,
    change: impl FnOnce() + 'static,
) {
    let (phase, act) = steps.remove(pass - 1).expect("a step for the pass");
    let both = move || {
        act();
        change();
    };
    steps.insert(pass - 1, (phase, Box::new(both)));
}

/// The fixture's count of uevents, 7065 until a case sends one.
fn uevents(fixture: &Fixture) -> u64 {
    let count = fs::read_to_string(fixture.host.sys.join("kernel/uevent_seqnum")).unwrap();
    count.trim().parse().unwrap()
}

/// The host's count of uevents moves with an event of any device of the host, so a pass it moved across says
/// nothing of the interface, and the whole read is made again. The state is the one a host that sends no uevent
/// gives, whether one pass or seven passes met an event: the eighth pass is the last, and its state counts. A
/// capture of one pass refuses the second row, and one of seven passes the third. In the fourth row a further event
/// falls between the seventh pass and the eighth, behind the one's closing reading and ahead of the other's opening
/// one: a capture that opens a pass with the reading that closed the pass before it finds the eighth moved as well,
/// and refuses.
#[test]
fn an_event_of_another_device_costs_the_capture_a_further_pass_and_no_refusal() {
    let still = NetState {
        mtu: NonZeroU32::new(9001).unwrap(),
        up: true,
        addresses: vec!["10.0.1.5/24 brd 10.0.1.255 metric 1003".into()],
        routes: vec!["10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003".into()],
    };
    for (moved, between) in [(0, 0), (1, 0), (7, 0), (7, 1)] {
        let fixture = Rc::new(Fixture::new(512));
        let binder = Rc::new(new_binder(&fixture));
        let (mut steps, begun) = uevents_inside(&fixture, &binder, moved);
        let sending = Rc::clone(&fixture);
        ahead_of_pass(&mut steps, 8, move || send_uevents(&sending, between));
        let state = under(steps, || binder.host.net_state(&binder.kernel, "ens6"));
        assert_eq!(
            (state, begun.get(), uevents(&fixture)),
            (
                Ok(still.clone()),
                moved + 1,
                7065 + 3 * u64::from(moved) + between
            ),
            "(the state, the passes begun, the count of uevents), {moved} passes met an event and {between} fell \
             ahead of the eighth"
        );
    }
}

/// A further pass that cannot read the count of uevents as it opens ends the capture with `Unverifiable("name")`
/// at once, as a first pass does: it feeds no listing, and no pass follows it. The count is a number again at the
/// next listing and ahead of the next pass, so a capture that lists all the same, or that takes the failed reading
/// for a count that moved, gives a state.
#[test]
fn a_further_pass_that_cannot_read_the_count_as_it_opens_ends_the_capture_and_lists_nothing() {
    for unread in [Some("no number\n"), None] {
        let fixture = Rc::new(Fixture::new(512));
        let binder = Rc::new(new_binder(&fixture));
        let counter = fixture.host.sys.join("kernel/uevent_seqnum");
        let again = || {
            let counter = counter.clone();
            move || fs::write(counter, "7069\n").unwrap()
        };
        let (mut steps, begun) = uevents_inside(&fixture, &binder, 1);
        ahead_of_pass(&mut steps, 3, again());
        let (lost, listing, listed) = (counter.clone(), again(), Rc::clone(&binder));
        ahead_of_pass(&mut steps, 2, move || {
            match unread {
                Some(text) => fs::write(lost, text).unwrap(),
                None => fs::remove_file(lost).unwrap(),
            }
            let listing = Some((
                OWN_ROUTES.to_owned(),
                Box::new(listing) as Box<dyn FnOnce()>,
            ));
            listed.kernel.during_run.replace(listing);
        });
        let state = under(steps, || binder.host.net_state(&binder.kernel, "ens6"));
        let runs = binder.kernel.runs.borrow();
        let listings = runs.iter().filter(|run| *run == OWN_ROUTES).count();
        assert_eq!(
            (state, begun.get(), listings),
            (Err(EniError::Unverifiable("name")), 2, 1),
            "(the state, the passes begun, the passes that listed) behind {unread:?}"
        );
    }
}

/// A capture hands out a state only from a pass across which the host's count of uevents stood still, so a count
/// that moves in every pass refuses `Unverifiable("name")` behind the eighth pass, with no state and no listing of
/// any pass. A capture with no bound begins more passes than eight, and one that hands out its last pass's state
/// gives a state here.
#[test]
fn a_count_of_uevents_that_moves_in_every_pass_refuses_the_capture_behind_its_last_pass() {
    let fixture = Rc::new(Fixture::new(512));
    let binder = Rc::new(new_binder(&fixture));
    let (steps, begun) = uevents_inside(&fixture, &binder, u32::MAX);
    let (state, kept) = under(steps, || {
        (binder.host).net_state_listed(&binder.kernel, None, "ens6", None)
    });
    assert_eq!(
        (state, kept.classes(), begun.get(), uevents(&fixture)),
        (
            Err(EniError::Unverifiable("name")),
            EniClasses::default(),
            8,
            7065 + 3 * 8
        ),
        "(the state, the classes, the passes begun, the count of uevents)"
    );
}

/// A count of uevents that cannot be read behind a pass is a refusal and no moved count, so the capture refuses
/// `Unverifiable("name")` at once, also where the next reading would find a number again. A capture that takes the
/// two for one begins a second pass here and gives its state.
#[test]
fn a_count_of_uevents_that_cannot_be_read_behind_a_pass_begins_no_further_pass() {
    for unread in [Some("no number\n"), None] {
        let fixture = Rc::new(Fixture::new(512));
        let binder = Rc::new(new_binder(&fixture));
        let (mut steps, begun) = uevents_inside(&fixture, &binder, 0);
        let counter = fixture.host.sys.join("kernel/uevent_seqnum");
        let again = counter.clone();
        ahead_of_pass(&mut steps, 2, move || fs::write(&again, "7066\n").unwrap());
        let lost = Box::new(move || match unread {
            Some(text) => fs::write(&counter, text).unwrap(),
            None => fs::remove_file(&counter).unwrap(),
        });
        (binder.kernel.during_run).replace(Some((OWN_ROUTES.to_owned(), lost)));
        let state = under(steps, || binder.host.net_state(&binder.kernel, "ens6"));
        assert_eq!(
            (state, begun.get()),
            (Err(EniError::Unverifiable("name")), 1),
            "(the state, the passes begun) behind {unread:?}"
        );
    }
}

/// What a bind of the volume and the ENI left: its answer, the passes the read under test began, the writes that
/// name the ENI's function, the drivers of the controller and of the ENI, and whether the record stands.
type Left = (Result<(), String>, u32, usize, [Option<String>; 2], bool);

/// What the read under test met as it began: the controller's driver, and whether the record stood; and whether the
/// bind had written any driver file by its end.
type Met = (Option<String>, bool, bool);

/// Binds the volume and the ENI, and has the host send uevents inside each of the first `moved` passes of one of
/// the bind's two reads of the interface: the second one where `second` is set, which stands behind the move of
/// the volume's controller to `vfio-pci`.
fn bound_beside_uevents(second: bool, moved: u32) -> (Left, Met) {
    let fixture = Rc::new(Fixture::new(4096));
    let binder = Rc::new(new_binder(&fixture));
    let (mut passes, begun) = uevents_inside(&fixture, &binder, moved);
    let met = Rc::new(Cell::default());
    let (sampled, sampling) = (Rc::clone(&met), Rc::clone(&fixture));
    ahead_of_pass(&mut passes, 1, move || {
        let record = mappings_path(&sampling.state_dir()).exists();
        sampled.set((sampling.host.driver(BDF), record));
    });
    let mut steps: VecDeque<Step> = VecDeque::new();
    if second {
        // The controller's second check and, behind its move, the ENI's.
        for _ in 0..2 {
            steps.push_back(("secondCapture", Box::new(|| ())));
        }
    }
    steps.extend(passes);
    let bound = under(steps, || {
        bind_eni(&binder, Some(VOLUME), &FakeMetadata::new())
    });
    let writes = binder.kernel.writes.borrow();
    let to_the_eni = (writes.iter())
        .filter(|(file, value)| value == ENI_BDF || file.contains(ENI_BDF))
        .count();
    let (controller, record) = met.take();
    let left = (
        bound.map(drop).map_err(|refusal| refusal.to_string()),
        begun.get(),
        to_the_eni,
        [BDF, ENI_BDF].map(|bdf| fixture.host.driver(bdf)),
        mappings_path(&fixture.state_dir()).exists(),
    );
    (left, (controller, record, !writes.is_empty()))
}

/// The second read of a bind stands where the volume's controller has left its kernel driver. An event of another
/// device inside that read costs it one more pass: the controller stays on `vfio-pci`, the ENI follows it, and the
/// record stands. A read of one pass refuses there and takes the volume back. A bind that moves the controller
/// behind its last read alone meets it on `nvme` there.
#[test]
fn an_event_inside_the_second_read_of_a_bind_leaves_the_volume_bound_and_the_bind_ends_well() {
    let vfio = || Some("vfio-pci".to_owned());
    let (left, met) = bound_beside_uevents(true, 1);
    assert_eq!(
        left,
        (Ok(()), 2, 3, [vfio(), vfio()], true),
        "(the bind, the passes of its second read, the writes that name the ENI, the drivers of the controller and \
         of the ENI, the record)"
    );
    assert_eq!(
        met,
        (vfio(), true, true),
        "(the controller's driver and the record as the second read began, a driver file written)"
    );
}

/// A count of uevents that moves in every pass refuses a bind at either of its two reads with no driver written
/// for the ENI and no record left. The first read meets the controller on `nvme` and no record, and its refusal
/// writes no driver file at all. The second meets the controller on `vfio-pci` and the record, and the controller
/// stands on `nvme` again behind it, as behind every refusal of that read. The second read makes nine passes: the one
/// beside the metadata's listing, which answers nothing, and the eight of the read made anew. A bind that takes the
/// last pass's state moves the ENI.
#[test]
fn a_count_of_uevents_that_moves_in_every_pass_refuses_a_bind_with_no_driver_written_for_the_eni() {
    for second in [false, true] {
        let (left, met) = bound_beside_uevents(second, u32::MAX);
        assert_eq!(
            left,
            (
                Err("Eni(Unverifiable(\"name\"))".to_owned()),
                if second { 9 } else { 8 },
                0,
                [Some("nvme".to_owned()), Some("ena".to_owned())],
                false
            ),
            "at the bind's second read: {second}"
        );
        let driver = if second { "vfio-pci" } else { "nvme" };
        assert_eq!(
            met,
            (Some(driver.to_owned()), second, second),
            "(the controller's driver and the record as the read began, a driver file written), at the bind's \
             second read: {second}"
        );
    }
}

/// The second look of a bind reads the interface while the metadata still lists the interfaces, and throws that read
/// away where the list changed, here by an interface of another device. That read makes one pass: further ones would
/// spend the 15 seconds the whole look has. Each pass takes six of them on the fake clock.
///
/// - A changed list, and an event in the first pass: the thrown-away pass and the one behind the list end at 12
///   seconds and the bind ends well, as it does on a host that sends no event. A look whose first read makes its
///   further pass as well ends at 18 and refuses with `Limit("deadline")`.
/// - The same list and an event in the first pass: that pass serves nothing and the interface is read anew. A look
///   that takes a moved first pass for a refusal ends with `name`.
/// - A changed list and no event: the premise, two passes.
/// - The same list and an event in every pass, where a pass takes no time: the first pass and the eight of the read
///   made anew, and the refusal leaves the ENI on its driver.
#[test]
fn the_read_a_changed_list_throws_away_makes_one_pass_and_leaves_the_second_look_its_time() {
    let name = || Err("Eni(Unverifiable(\"name\"))".to_owned());
    for (grown, moved, pass, expected) in [
        (true, 1, 6, (Ok(()), 2, "vfio-pci")),
        (false, 1, 6, (Ok(()), 2, "vfio-pci")),
        (true, 0, 6, (Ok(()), 2, "vfio-pci")),
        (false, u32::MAX, 0, (name(), 9, "ena")),
    ] {
        let (fixture, longer) = with_secondary();
        let fixture = Rc::new(fixture);
        let binder = Rc::new(new_binder(&fixture));
        let metadata = Rc::new(FakeMetadata::new());
        let (passes, begun) = uevents_inside(&fixture, &binder, moved);
        let passes = passes.into_iter().map(|(phase, act)| {
            let binder = Rc::clone(&binder);
            let lasting = move || {
                act();
                let clock = &binder.kernel.clock;
                clock.set(clock.get() + Duration::from_secs(pass));
            };
            (phase, Box::new(lasting) as Box<dyn FnOnce()>)
        });
        let listing = Rc::clone(&metadata);
        let second = move || {
            if grown {
                let listed = longer.0.into_inner().unwrap();
                *listing.0.lock().unwrap() = listed;
            }
        };
        let second: Step = ("secondCapture", Box::new(second));
        let steps = std::iter::once(second).chain(passes).collect();
        let bound = under(steps, || bind_eni(&binder, None, &metadata));
        let bound = bound.map(drop).map_err(|refusal| refusal.to_string());
        let driver = fixture.host.driver(ENI_BDF);
        assert_eq!(
            (bound, begun.get(), driver.as_deref().unwrap_or_default()),
            expected,
            "(the bind, the passes of its second look, the ENI's driver): the list changed: {grown}, {moved} passes \
             met an event, {pass} s a pass"
        );
    }
}

/// A capture's state is the state of its last pass, whole. Ahead of the second pass the fields its state comes from
/// take other values: the MTU, the link state, the address's metric and the routes, and the class of the default
/// routes is no longer empty. A capture that keeps any one of these from its first pass gives a state no pass read.
/// The fields vary one by one, each in the one source the capture takes it from, and the two views are no two dumps
/// of a kernel: the complete route listing stays as it was while the device's listing changes, and the link listing
/// shows the link up at an MTU of 9001 in both passes.
#[test]
fn an_interface_that_changed_between_two_passes_is_captured_as_the_last_pass_read_it() {
    const ENTRIES: &str = "local 10.0.1.5 table local proto kernel scope host src 10.0.1.5\n\
                           broadcast 10.0.1.255 table local proto kernel scope link src 10.0.1.5\n";
    const SUBNET: &str = "10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 513";
    const DEFAULT: &str = "default via 10.0.1.1 proto dhcp src 10.0.1.5 metric 513";
    let class = |listed: &[&str]| EniClass {
        listed: listed.iter().map(|entry| (*entry).to_owned()).collect(),
        whole: true,
    };
    let classes = |defaults: &[&str]| EniClasses {
        defaults: class(defaults),
        tables: class(&[]),
        rules: class(&[]),
    };
    let fixture = Rc::new(Fixture::new(512));
    let binder = Rc::new(new_binder(&fixture));
    let net = fixture.host.sys.join("class/net/ens6");
    fs::write(net.join("flags"), "0x1002\n").unwrap();
    set(&binder.kernel, OWN_ROUTES, Some(ENTRIES.to_owned()));
    let read = || {
        let (state, kept) = (binder.host).net_state_listed(&binder.kernel, None, "ens6", None);
        (state, kept.classes())
    };
    let down = NetState {
        mtu: NonZeroU32::new(9001).unwrap(),
        up: false,
        addresses: vec!["10.0.1.5/24 brd 10.0.1.255 metric 1003".into()],
        routes: Vec::new(),
    };
    assert_eq!(
        read(),
        (Ok(down), classes(&[])),
        "premise: the link is down"
    );
    let (mut steps, begun) = uevents_inside(&fixture, &binder, 1);
    let changing = Rc::clone(&binder);
    ahead_of_pass(&mut steps, 2, move || {
        fs::write(net.join("mtu"), "1500\n").unwrap();
        fs::write(net.join("flags"), "0x1003\n").unwrap();
        let address = fake_links::ens6_address().metric(513);
        fake_links::script_addresses(&changing.kernel, &fake_links::ens6(), &[address]);
        let routes = format!("{SUBNET}\n{DEFAULT}\n{ENTRIES}");
        set(&changing.kernel, OWN_ROUTES, Some(routes));
    });
    let up = NetState {
        mtu: NonZeroU32::new(1500).unwrap(),
        up: true,
        addresses: vec!["10.0.1.5/24 brd 10.0.1.255 metric 513".into()],
        routes: vec![SUBNET.into(), DEFAULT.into()],
    };
    assert_eq!(under(steps, read), (Ok(up), classes(&[DEFAULT])));
    assert_eq!(begun.get(), 2, "the passes begun");
}

/// All passes of a capture share the 30 seconds its first programs have. On the fake clock a pass takes two runs of
/// each of its three settled listings. Where the first pass ends as those 30 seconds end and the count of uevents
/// moved across it, the capture refuses with no further pass begun and no further listing started; where a second
/// pass fits, it serves. A capture bounded by its count of passes alone begins eight in the first row.
#[test]
fn no_further_pass_of_a_capture_begins_once_the_time_of_its_first_programs_has_passed() {
    let refused = Err(EniError::Unverifiable("name"));
    for (run, moved, expected) in [
        (5, u32::MAX, (refused, 1, 3, 30)),
        (2, 1, (Ok(()), 2, 6, 24)),
    ] {
        let fixture = Rc::new(Fixture::new(512));
        let binder = Rc::new(new_binder(&fixture));
        let kernel = Deadlined {
            kernel: &binder.kernel,
            run: Rc::new(Cell::new(Duration::from_secs(run))),
            started: Cell::new(0),
        };
        let (steps, begun) = uevents_inside(&fixture, &binder, moved);
        let ahead = kernel.now();
        let state = under(steps, || binder.host.net_state(&kernel, "ens6").map(drop));
        let took = (kernel.now() - ahead).as_secs();
        assert_eq!(
            (state, begun.get(), kernel.started.get(), took),
            expected,
            "(the state, the passes begun, the settled listings started, the seconds taken), runs of {run} s"
        );
    }
}

/// The programs of a further pass of a capture end by the 30 seconds of its first programs, and not by 30 seconds of
/// their own. Two passes of 12 seconds on the fake clock each meet an event. The third begins behind 24 seconds,
/// meets none, and its second program passes the instant, so the capture refuses with `"ip"` as for every listing
/// past its deadline. A capture that gives each pass's programs their own 30 seconds hands out a state behind 36.
#[test]
fn the_programs_of_a_further_pass_of_a_capture_end_by_the_time_of_its_first_programs() {
    let fixture = Rc::new(Fixture::new(512));
    let binder = Rc::new(new_binder(&fixture));
    let kernel = Deadlined {
        kernel: &binder.kernel,
        run: Rc::new(Cell::new(Duration::from_secs(2))),
        started: Cell::new(0),
    };
    let (steps, begun) = uevents_inside(&fixture, &binder, 2);
    let state = under(steps, || binder.host.net_state(&kernel, "ens6").map(drop));
    assert_eq!(
        (state, begun.get()),
        (Err(EniError::Unverifiable("ip")), 3),
        "(the state, the passes begun)"
    );
}

/// Each of the four programs of a further pass gets the same instant to end by, the 30 seconds of the capture's
/// first programs, counted from ahead of their start. Here the first programs are started ahead of the capture, 3
/// seconds pass until the capture takes them, and its first two passes take 7 seconds each and meet an event. The
/// first programs get no instant, and those of the second and of the third pass get the first ones' end. A capture
/// that counts from its own begin, or from the start of each pass's programs, gives later instants, and one that
/// leaves out a program gives it none.
#[test]
fn each_program_of_a_further_pass_gets_the_end_of_the_first_programs_to_end_by() {
    let fixture = Rc::new(Fixture::new(512));
    let binder = Rc::new(new_binder(&fixture));
    let kernel = Ordered {
        kernel: &binder.kernel,
        events: std::cell::RefCell::default(),
        ends: std::cell::RefCell::default(),
    };
    let passing = |seconds| {
        let binder = Rc::clone(&binder);
        move || {
            let clock = &binder.kernel.clock;
            clock.set(clock.get() + Duration::from_secs(seconds));
        }
    };
    let ends = kernel.now() + Duration::from_secs(30);
    let shows = IpShows::start(&kernel, &binder.host).unwrap();
    passing(3)();
    let (mut steps, begun) = uevents_inside(&fixture, &binder, 2);
    ahead_of_pass(&mut steps, 1, passing(7));
    ahead_of_pass(&mut steps, 2, passing(7));
    let (state, _) = under(steps, || {
        (binder.host).net_state_listed(&kernel, Some(shows), "ens6", None)
    });
    assert_eq!((state.map(drop), begun.get()), (Ok(()), 3), "premise");
    let programs = ["-4 -o", "-6 -json", "-4 -json", "-json -details"];
    let given = programs.map(|program| (program.to_owned(), ends));
    assert_eq!(*kernel.ends.borrow(), [given.clone(), given].concat());
}

/// A capture asks the clock for an instant 30 seconds ahead of it, which a clock near the last instant it can
/// represent does not have. The first pass then runs as on every host and gives its state. Where an event of another
/// device falls inside it, the capture refuses with `"name"` and begins no further pass, since nothing could end
/// one. A capture that adds the 30 seconds unchecked panics in both rows, and one that goes on with no instant gives
/// a state in the second.
#[test]
fn a_clock_with_no_instant_30_seconds_ahead_leaves_the_capture_its_first_pass_alone() {
    for (moved, expected) in [(0, Ok(())), (1, Err(EniError::Unverifiable("name")))] {
        let fixture = Rc::new(Fixture::new(512));
        let binder = Rc::new(new_binder(&fixture));
        let clock = &binder.kernel.clock;
        let last = (0..64).rev().fold(clock.get(), |last, bit| {
            (last.checked_add(Duration::from_secs(1 << bit))).unwrap_or(last)
        });
        clock.set(last - Duration::from_secs(20));
        assert_eq!(
            clock.get().checked_add(Duration::from_secs(30)),
            None,
            "premise"
        );
        let (steps, begun) = uevents_inside(&fixture, &binder, moved);
        let state = under(steps, || binder.host.net_state(&binder.kernel, "ens6"));
        assert_eq!(
            (state.map(drop), begun.get()),
            (expected, 1),
            "(the state, the passes begun), {moved} passes met an event"
        );
    }
}

/// Resolves the ENI once while `during`, the work the resolution runs on the located device before it reads that
/// device's function, finds the names as the case leaves them, and returns the device and function the resolution
/// gave with what a resolution of the tree after it gives. A second ENA function, `0000:00:07.0`, carries another
/// MAC as `ens7` throughout. With `swapped`, the ENI's device takes the name `ens9` and the second device the
/// name `ens6` during that work, as `ip link set ens6 name ens9` and then `ip link set ens7 name ens6` make them:
/// each rename changes the name in `proc/net/dev` and in sysfs and sends one uevent, and both end before the
/// resolution reads the function.
fn resolve_beside_a_name_swap(swapped: bool) -> [Result<(String, String), EniError>; 2] {
    let fixture = Fixture::new(512);
    let metadata = FakeMetadata::new();
    let class = fixture.host.sys.join("class/net");
    fixture.netdev("ens7", "0000:00:07.0", "0a:11:22:33:44:66", 0x1003);
    let named = |eni: super::eni::Eni| (eni.netdev, eni.bdf);
    let first = fixture
        .host
        .resolve_eni_while(&SysfsKernel, &metadata, ENI, None, |_| {
            if swapped {
                let listing = fixture.host.proc.join("thread-self/net/dev");
                let counter = fixture.host.sys.join("kernel/uevent_seqnum");
                rename_listed(&listing, "ens6", "ens9");
                fs::rename(class.join("ens6"), class.join("ens9")).unwrap();
                fs::write(&counter, "7066\n").unwrap();
                rename_listed(&listing, "ens7", "ens6");
                fs::rename(class.join("ens7"), class.join("ens6")).unwrap();
                fs::write(&counter, "7067\n").unwrap();
            }
        })
        .map(|(eni, (), _)| named(eni));
    [first, fixture.host.resolve_eni(&metadata, ENI).map(named)]
}

/// The resolution gives the function of the one device that carries the ENI's permanent MAC, so it refuses when a
/// device that never carried it takes the ENI device's name between the listing that located the ENI's device and
/// the read of its function. The resolution of the tree after the swap is the premise that the MAC still names the
/// ENI's own function.
#[test]
fn a_device_that_takes_the_eni_name_during_the_resolution_does_not_lend_its_function() {
    let [first, after] = resolve_beside_a_name_swap(true);
    assert_eq!(
        after,
        Ok(("ens9".to_owned(), ENI_BDF.to_owned())),
        "premise: the ENI's MAC names its own function under the new name"
    );
    assert_eq!(
        first,
        Err(EniError::Unverifiable("class/net")),
        "the resolution gave a function read under a name that no longer carries the ENI's MAC"
    );
}

/// The function the resolution gives is that of a device that carries the ENI's MAC. Here the second device holds
/// the ENI device's name through the whole read of the function, and the ENI's device takes the name back before
/// the MAC is read under it again: the names swap during the work on the located device, as in the case above, and
/// swap back once the function's read has taken its last reading of the uevent counter. The name then carries the
/// ENI's MAC, and the function read under it is the second device's. The resolution refuses.
///
/// Two FIFOs time the second swap. The function's read opens the second device's `addr_assign_type` after its
/// first reading of the counter, and the counter becomes a FIFO there, so its next reading, the read's last, waits
/// for the swap back.
#[test]
fn a_device_that_holds_the_eni_name_only_while_the_function_is_read_does_not_lend_its_function() {
    use std::io::Write;
    let fixture = Fixture::new(512);
    let metadata = FakeMetadata::new();
    let class = fixture.host.sys.join("class/net");
    let listing = fixture.host.proc.join("thread-self/net/dev");
    let counter = fixture.host.sys.join("kernel/uevent_seqnum");
    let assigned = class.join("ens6/addr_assign_type");
    fixture.netdev("ens7", "0000:00:07.0", "0a:11:22:33:44:66", 0x1003);
    let swap = |from: &str, to: &str| {
        rename_listed(&listing, from, to);
        fs::rename(class.join(from), class.join(to)).unwrap();
    };
    let sink = |fifo: &Path| fs::OpenOptions::new().write(true).open(fifo).unwrap();
    let back = std::thread::scope(|scope| {
        let renamer = std::cell::RefCell::new(None);
        let resolved = fixture
            .host
            .resolve_eni_while(&SysfsKernel, &metadata, ENI, None, |_| {
                swap("ens6", "ens9");
                swap("ens7", "ens6");
                fs::write(&counter, "7067\n").unwrap();
                make_fifo(&assigned);
                let spawned = scope.spawn(|| {
                    let mut pass = sink(&assigned);
                    make_fifo(&counter);
                    fs::remove_file(&assigned).unwrap();
                    fs::write(&assigned, "0\n").unwrap();
                    let _sent = pass.write_all(b"0\n");
                    drop(pass);
                    let mut last = sink(&counter);
                    swap("ens6", "ens7");
                    swap("ens9", "ens6");
                    fs::remove_file(&counter).unwrap();
                    fs::write(&counter, "7069\n").unwrap();
                    let _sent = last.write_all(b"7067\n");
                });
                renamer.replace(Some(spawned));
            })
            .map(|(eni, (), _)| (eni.netdev, eni.bdf));
        // A resolution that ended before either read releases the writer
        // here, with one read end of each FIFO held until the writer has ended.
        hold_readers(&[&assigned, &counter], || {
            (renamer.borrow().as_ref()).is_none_or(|spawned| spawned.is_finished())
        });
        if let Some(spawned) = renamer.into_inner() {
            spawned.join().unwrap();
        }
        resolved
    });
    assert_eq!(
        fixture
            .host
            .resolve_eni(&metadata, ENI)
            .map(|eni| (eni.netdev, eni.bdf)),
        Ok(("ens6".to_owned(), ENI_BDF.to_owned())),
        "premise: the names swapped back, and the MAC names the ENI's own function"
    );
    assert_eq!(
        back,
        Err(EniError::Unverifiable("class/net")),
        "the resolution gave a function read while another device held the name"
    );
}

/// The sibling without the swap: the same tree and the same second device resolve the ENI's own function.
#[test]
fn a_second_device_that_keeps_its_name_during_the_resolution_leaves_the_eni_function() {
    let own = Ok(("ens6".to_owned(), ENI_BDF.to_owned()));
    assert_eq!(resolve_beside_a_name_swap(false), [own.clone(), own]);
}

/// The addresses captured for `ens6` where its one address is `word`, an
/// address and its prefix length, with the broadcast address 10.0.1.255.
fn captured(word: &str) -> Result<Vec<String>, EniError> {
    let fixture = Fixture::new(512);
    let kernel = FakeKernel::new(&fixture.host);
    let (local, prefix) = word
        .split_once('/')
        .expect("an address and its prefix length");
    let prefix = prefix.parse().expect("a prefix length");
    fake_links::script_addresses(
        &kernel,
        &fake_links::ens6(),
        &[inet(local, prefix).broadcast("10.0.1.255")],
    );
    let host: &Host = &fixture.host;
    host.net_state(&kernel, "ens6").map(|state| state.addresses)
}

/// Release replays each address through `ip -batch`, where `#` starts a
/// comment, a NUL ends the line `ip` reads and an opening quote starts a
/// quoted word, so the capture refuses an address whose member `local` holds
/// a `#` or a NUL or opens with a quote.
#[test]
fn an_unreplayable_captured_address_word_refuses() {
    for (word, refusal) in [
        ("10.0.1.5#x/24", "addresses"),
        ("#10.0.1.5/24", "addresses"),
        ("10.0.1.5\0x/24", "ip"),
        ("\"10.0.1.5/24", "addresses"),
        ("'10.0.1.5/24", "addresses"),
    ] {
        assert_eq!(
            captured(word),
            Err(EniError::Unverifiable(refusal)),
            "the capture must refuse the address word {word:?}"
        );
    }
}

/// An address of ordinary words is captured as the specification the bind
/// records and release replays: the address and prefix, then its `brd`.
#[test]
fn an_ordinary_captured_address_is_recorded() {
    assert_eq!(
        captured("10.0.1.5/24"),
        Ok(vec!["10.0.1.5/24 brd 10.0.1.255".to_owned()])
    );
}

/// The metadata path of `field` of the dataplane interface.
fn path(field: &str) -> String {
    format!("network/interfaces/macs/0a:11:22:33:44:55/{field}")
}

/// The fixture's metadata with the dataplane interface at device number
/// `device` and its `network-card` entry absent, or holding `card`.
fn metadata(device: u32, card: Option<u32>) -> FakeMetadata {
    let metadata = FakeMetadata::new();
    {
        let mut paths = metadata.0.lock().unwrap();
        paths.insert(path("device-number"), device.to_string());
        match card {
            Some(card) => paths.insert(path("network-card"), card.to_string()),
            None => paths.remove(&path("network-card")),
        };
    }
    metadata
}

/// What the fixture's unchanged metadata lets a resolution see, for a
/// prefetched resolution of the same interface.
fn sighting(fixture: &Fixture) -> Sighting {
    let (_, (), seen) = fixture
        .host
        .resolve_eni_while(&SysfsKernel, &FakeMetadata::new(), ENI, None, |_| ())
        .unwrap();
    seen
}

/// The dataplane interface resolved through `metadata`, ordinarily and then
/// with every request prefetched.
fn both(metadata: &FakeMetadata) -> [Result<Eni, EniError>; 2] {
    let fixture = Fixture::new(512);
    let seen = sighting(&fixture);
    let ordinary = fixture.host.resolve_eni(metadata, ENI);
    let prefetched = fixture
        .host
        .resolve_eni_while(&SysfsKernel, metadata, ENI, Some(&seen), |_| ())
        .map(|(eni, (), _)| eni);
    [ordinary, prefetched]
}

/// A missing `network-card` entry reads as card 0, so an interface at device
/// number 0 without the entry is the instance's primary interface and
/// refuses, in an ordinary resolution and in a prefetched one.
#[test]
fn device_zero_with_no_network_card_entry_is_refused_as_the_primary_interface() {
    for (resolved, how) in both(&metadata(0, None))
        .into_iter()
        .zip(["ordinary", "prefetched"])
    {
        assert_eq!(
            resolved.map(|eni| (eni.device_number, eni.network_card)),
            Err(EniError::Primary),
            "{how}: device number 0 on the card a missing entry reads as, card 0"
        );
    }
}

/// A missing `network-card` entry reads as card 0: an interface at device
/// number 1 without the entry resolves, on card 0, in an ordinary resolution
/// and in a prefetched one.
#[test]
fn device_one_with_no_network_card_entry_resolves_on_card_zero() {
    for (resolved, how) in both(&metadata(1, None))
        .into_iter()
        .zip(["ordinary", "prefetched"])
    {
        assert_eq!(
            resolved.map(|eni| (eni.device_number, eni.network_card)),
            Ok((1, 0)),
            "{how}: a missing entry reads as card 0"
        );
    }
}

/// Device number 0 on an explicit card 1 resolves, so the refusal of device
/// number 0 without a `network-card` entry comes from the card the missing
/// entry reads as.
#[test]
fn device_zero_on_an_explicit_card_one_resolves() {
    for (resolved, how) in both(&metadata(0, Some(1)))
        .into_iter()
        .zip(["ordinary", "prefetched"])
    {
        assert_eq!(
            resolved.map(|eni| (eni.device_number, eni.network_card)),
            Ok((0, 1)),
            "{how}"
        );
    }
}

/// A MAC other than the ENI's.
const OTHER_MAC: &str = "0a:11:22:33:44:99";

/// The fixture host with a second network device `other` at interface index 9 under [`OTHER_MAC`], holding the
/// address 10.9.0.2/24 and its prefix route, which the host's complete route listing prints. With `stacked`, the
/// device is stacked on `ens6`: sysfs links the two as the kernel links an upper device and its lower one.
fn host_with(other: &str, stacked: bool) -> (Fixture, FakeKernel) {
    let fixture = Fixture::new(512);
    let net = fixture.host.sys.join("class/net");
    fixture.file(
        &format!("sys/class/net/{other}/address"),
        &format!("{OTHER_MAC}\n"),
    );
    fixture.file(&format!("sys/class/net/{other}/ifindex"), "9\n");
    if stacked {
        std::os::unix::fs::symlink(
            format!("../{other}"),
            net.join("ens6").join(format!("upper_{other}")),
        )
        .unwrap();
        std::os::unix::fs::symlink("../ens6", net.join(other).join("lower_ens6")).unwrap();
    }
    let kernel = FakeKernel::new(&fixture.host);
    kernel.outputs.borrow_mut().insert(
        "ip -4 -o route show table all".into(),
        Some(format!(
            "10.0.1.0/24 dev ens6 proto kernel scope link src 10.0.1.5 metric 1003\n\
             10.9.0.0/24 dev {other} proto kernel scope link src 10.9.0.2\n{ENS6_LOCAL}"
        )),
    );
    (fixture, kernel)
}

/// The capture of `ens6` on [`host_with`].
fn captured_with(other: &str, stacked: bool) -> Result<NetState, EniError> {
    let (fixture, kernel) = host_with(other, stacked);
    let host: &Host = &fixture.host;
    host.net_state(&kernel, "ens6")
}

/// Removing the ENI's device also removes any macvlan, VLAN and VXLAN devices stacked on it.
/// Release replays the state of the ENI's device alone.
/// The capture refuses with `"upper"` while sysfs shows an upper device on the ENI's device.
#[test]
fn the_capture_refuses_a_device_another_device_is_stacked_on() {
    let uppers = ["mv0", "ens6.5", "vxlan7"];
    for upper in uppers {
        let (fixture, _) = host_with(upper, true);
        assert_eq!(
            fixture
                .host
                .resolve_eni(&FakeMetadata::new(), ENI)
                .map(|eni| eni.netdev),
            Ok("ens6".to_owned()),
            "premise: the resolution passes a stacked device under another MAC"
        );
    }
    for upper in uppers {
        assert_eq!(
            captured_with(upper, true),
            Err(EniError::Unverifiable("upper")),
            "ens6 under the upper device {upper}, which the bind removes while release replays ens6 alone"
        );
    }
}

/// The same second device with no link to the ENI's device stays when the function leaves `ena`, with its
/// route, so the capture admits the ENI's device and records its own state alone.
#[test]
fn the_capture_admits_a_device_beside_an_unrelated_device() {
    let alone = {
        let fixture = Fixture::new(512);
        let kernel = FakeKernel::new(&fixture.host);
        let host: &Host = &fixture.host;
        host.net_state(&kernel, "ens6")
    };
    assert!(alone.is_ok(), "premise: the fixture's device is admitted");
    for other in ["mv0", "ens6.5", "vxlan7"] {
        assert_eq!(captured_with(other, false), alone, "{other}");
    }
}

fn inet(local: &str, prefix: u32) -> Address {
    Address::inet(local, prefix, "ens6")
}

fn listing_of(addresses: &[Address]) -> String {
    fake_links::addressed(&fake_links::ens6(), addresses)
}

fn address() -> String {
    listing_of(&[inet("10.0.1.5", 24).broadcast("10.0.1.255")])
}

fn address_metric_7() -> String {
    listing_of(&[inet("10.0.1.5", 24).metric(7).broadcast("10.0.1.255")])
}

/// An address of `ens6` whose network holds no gateway other than itself.
fn address_apart() -> String {
    listing_of(&[inet("10.0.9.5", 24).broadcast("10.0.9.255")])
}

/// The routes captured for `ens6` when `ip` lists `addresses` and, by device,
/// `routes`.
fn captured_routes(addresses: &str, routes: &str) -> Result<Vec<String>, EniError> {
    captured_state(&[(ADDRESSES, addresses), (ROUTES, routes)]).map(|state| state.routes)
}

/// The capture admits a gateway route only when an address or a route that
/// release replays first reaches its gateway. Release assigns the addresses,
/// and the kernel derives a link-scope prefix route for the first address of
/// each network. Release then replays the recorded routes as `route replace`:
/// host scope first, then link scope and every route with no gateway, then
/// the rest, each group in listed order. A `route replace` writes over the
/// route under its key, which is the destination, the type of service and
/// the metric, and neither the gateway nor the type, and the kernel takes a
/// gateway only through a unicast route of a nearer scope that is at least
/// `link`. A recorded route under the key of an address's prefix route
/// therefore replaces that prefix route when it is replayed, and the kernel
/// refuses a gateway route replayed after it whose gateway only that prefix
/// route reached; `ip -batch` stops there and the release fails.
///
/// In each state the gateway 10.0.1.1 of the route to 10.0.2.0/24 is reached
/// only through the prefix route the kernel derives from 10.0.1.5/24, and a
/// recorded route under that prefix route's key is replayed first: a gateway
/// route listed before it, a route with no gateway at scope site, a
/// multicast route, and a gateway route under the metric the address gives
/// its prefix route. The replay of the route to 10.0.2.0/24 finds no unicast
/// route of scope link over its gateway, so the capture must refuse the
/// state.
#[test]
fn the_capture_refuses_a_gateway_whose_prefix_route_an_earlier_replayed_route_replaces() {
    let states = [
        (
            &address(),
            "10.0.1.0/24 via 10.0.1.1\n10.0.2.0/24 via 10.0.1.1\n",
        ),
        (
            &address(),
            "10.0.1.0/24 scope site\n10.0.2.0/24 via 10.0.1.1\n",
        ),
        (
            &address(),
            "multicast 10.0.1.0/24 scope link\n10.0.2.0/24 via 10.0.1.1\n",
        ),
        (
            &address_metric_7(),
            "10.0.1.0/24 via 10.0.1.1 metric 7\n10.0.2.0/24 via 10.0.1.1\n",
        ),
    ];
    let admitted: Vec<&str> = states
        .into_iter()
        .filter(|(addresses, routes)| {
            captured_routes(addresses, routes) != Err(EniError::Unverifiable("routes"))
        })
        .map(|(_, routes)| routes)
        .collect();
    assert!(admitted.is_empty(), "the capture admitted {admitted:#?}");
}

/// The states beside those, whose replay the kernel takes: the prefix route
/// stands, or a unicast route of scope link stands in its place, when the
/// gateway route is replayed.
#[test]
fn the_capture_admits_a_gateway_whose_prefix_route_stands_at_its_replay() {
    for (addresses, routes) in [
        // The kernel's own prefix route is listed; its replay writes the same route.
        (
            &address(),
            "10.0.1.0/24 proto kernel scope link src 10.0.1.5\n10.0.2.0/24 via 10.0.1.1\n",
        ),
        // No route stands under the prefix route's key.
        (&address(), "10.0.2.0/24 via 10.0.1.1\n"),
        // The route under the key is itself the gateway route: the kernel resolves its gateway before it
        // replaces the prefix route.
        (&address(), "10.0.1.0/24 via 10.0.1.1\n"),
        // The route under the key is replayed after the gateway route that needs the prefix route.
        (
            &address(),
            "10.0.0.0/24 via 10.0.1.1\n10.0.1.0/24 via 10.0.1.1\n",
        ),
        // A route to the same destination under another metric or type of service leaves the prefix route.
        (
            &address(),
            "10.0.1.0/24 via 10.0.1.1 metric 5\n10.0.2.0/24 via 10.0.1.1\n",
        ),
        (
            &address(),
            "10.0.1.0/24 tos 0x10 via 10.0.1.1\n10.0.2.0/24 via 10.0.1.1\n",
        ),
        (
            &address_metric_7(),
            "10.0.1.0/24 via 10.0.1.1\n10.0.2.0/24 via 10.0.1.1\n",
        ),
    ] {
        assert_eq!(
            captured_routes(addresses, routes),
            Ok(listed(routes)),
            "{routes:?}"
        );
    }
}

/// The kernel looks a gateway up among the device's routes with no type of
/// service at scope link or nearer. Of those that hold the gateway, the
/// route with the longest prefix decides, and of several with that prefix
/// the one with the lowest metric: the kernel refuses the gateway when that
/// route is multicast. Release replays a multicast route of scope link or
/// host before every gateway route, so the capture must refuse each state
/// in which the lookup of 10.0.1.1 returns a multicast route: one under a
/// longer prefix than the prefix route of 10.0.1.5/24, with that prefix
/// route listed or not, listed before or after the gateway route, at scope
/// host, and under another metric; one of the prefix route's own network
/// under a lower metric than the address gives the prefix route; and one
/// beside a unicast route of scope link, of its network under a lower
/// metric, or under a longer prefix.
#[test]
fn the_capture_refuses_a_gateway_whose_lookup_returns_a_multicast_route() {
    let states = [
        (
            &address(),
            "10.0.1.0/24 proto kernel scope link src 10.0.1.5\nmulticast 10.0.1.0/28 scope link\n10.0.2.0/24 via 10.0.1.1\n",
        ),
        (
            &address(),
            "multicast 10.0.1.0/28 scope link\n10.0.2.0/24 via 10.0.1.1\n",
        ),
        (
            &address(),
            "10.0.2.0/24 via 10.0.1.1\nmulticast 10.0.1.0/28 scope link\n",
        ),
        (
            &address(),
            "multicast 10.0.1.0/28 scope host\n10.0.2.0/24 via 10.0.1.1\n",
        ),
        (
            &address(),
            "multicast 10.0.1.0/28 scope link metric 50\n10.0.2.0/24 via 10.0.1.1\n",
        ),
        (
            &address_metric_7(),
            "multicast 10.0.1.0/24 scope link\n10.0.2.0/24 via 10.0.1.1\n",
        ),
        (
            &address_apart(),
            "10.0.1.0/28 scope link metric 10\nmulticast 10.0.1.0/28 scope link metric 5\n10.0.2.0/24 via 10.0.1.1\n",
        ),
        (
            &address_apart(),
            "10.0.1.0/24 scope link\nmulticast 10.0.1.0/28 scope link\n10.0.2.0/24 via 10.0.1.1\n",
        ),
    ];
    let admitted: Vec<&str> = states
        .into_iter()
        .filter(|(addresses, routes)| {
            captured_routes(addresses, routes) != Err(EniError::Unverifiable("routes"))
        })
        .map(|(_, routes)| routes)
        .collect();
    assert!(admitted.is_empty(), "the capture admitted {admitted:#?}");
}

/// The states beside those, whose replay the kernel takes. The lookup of
/// the gateway passes over a multicast route that does not hold it, one at
/// scope site and one with a type of service. It returns a unicast route
/// before a multicast route under a shorter prefix, and before one of its
/// own network under a higher metric, whether the unicast route is a prefix
/// route or a listed route. The kernel takes a gateway that is one of the
/// device's addresses whatever route holds that address.
#[test]
fn the_capture_admits_a_gateway_whose_lookup_returns_a_unicast_route() {
    for (addresses, routes) in [
        (
            &address(),
            "multicast 10.0.1.0/28 scope link\n10.0.2.0/24 via 10.0.1.17\n",
        ),
        (
            &address(),
            "multicast 10.0.1.0/28 scope site\n10.0.2.0/24 via 10.0.1.1\n",
        ),
        (
            &address(),
            "multicast 10.0.1.0/28 tos 0x10 scope link\n10.0.2.0/24 via 10.0.1.1\n",
        ),
        (
            &address(),
            "multicast 10.0.0.0/16 scope link\n10.0.2.0/24 via 10.0.1.1\n",
        ),
        (
            &address_metric_7(),
            "multicast 10.0.1.0/24 scope link metric 8\n10.0.2.0/24 via 10.0.1.1\n",
        ),
        (
            &address_apart(),
            "10.0.1.0/28 scope link metric 10\nmulticast 10.0.1.0/28 scope link metric 20\n10.0.2.0/24 via 10.0.1.1\n",
        ),
        (
            &address_apart(),
            "10.0.1.0/24 scope link\nmulticast 10.0.1.0/28 scope link\n10.0.1.1 scope link\n10.0.2.0/24 via 10.0.1.1\n",
        ),
        (
            &address_apart(),
            "multicast 10.0.9.0/28 scope host\n10.0.3.0/24 via 10.0.9.5 scope link\n",
        ),
        (
            &address_apart(),
            "multicast 10.0.9.5 scope host\n10.0.3.0/24 via 10.0.9.5 scope link\n",
        ),
    ] {
        assert_eq!(
            captured_routes(addresses, routes),
            Ok(listed(routes)),
            "{routes:?}"
        );
    }
}

fn captured_state(listings: &[(&str, &str)]) -> Result<NetState, EniError> {
    captured_at("0x1003\n", listings)
}

fn captured_at(flags: &str, listings: &[(&str, &str)]) -> Result<NetState, EniError> {
    let fixture = Fixture::new(512);
    fixture.file("sys/class/net/ens6/flags", flags);
    let kernel = FakeKernel::new(&fixture.host);
    let complete = [(COMPLETE, "")];
    for (command, output) in complete.iter().chain(listings) {
        let local = if *command == COMPLETE {
            LOOPBACK_LOCAL
        } else {
            ""
        };
        let line = match *command {
            ADDRESSES => fake_links::address_listing("ens6"),
            command => format!("ip -4 -o {command}"),
        };
        (kernel.outputs.borrow_mut()).insert(line, Some(format!("{output}{local}")));
    }
    let host: &Host = &fixture.host;
    host.net_state(&kernel, "ens6")
}

/// `routes` as the capture records them, one per listed line.
fn listed(routes: &str) -> Vec<String> {
    routes.lines().map(str::to_owned).collect()
}

/// `ip` looks the word `all` of `table all` up among the host's table
/// names before it reads it as every table, and on a host whose names file
/// gives a table that name both IPv4 route listings of a capture hold that
/// one table: the ENI's routes of the main and local tables are left out,
/// and so is another device's route under a key of the ENI's, and no line
/// lists a `table`. A listing of every table prints the `table` word on
/// each route outside the main table, so the capture takes its listings as
/// of every table only where one route of either, with no encapsulation
/// block, lists a `table`, and refuses with `tables` where none does: beside
/// the named table's route alone, beside it and a route whose
/// encapsulation block lists a `table`, and beside two empty listings, as
/// a network namespace with no route outside the main table prints them.
/// The controls hold one route that lists its table: a local-table entry
/// of another device in the complete listing, the local-table entry of the
/// ENI's address in its own listing, and a `blackhole` route of table 7.
/// A main-table route of the ENI in its own listing is no witness, and
/// neither is the word `table` as a name: of a device, in the complete
/// listing, and of a protocol, in either listing.
#[test]
fn the_capture_refuses_route_listings_in_which_no_route_lists_a_table() {
    const NAMED: &str = "10.200.0.0/16 via 10.2.64.1 dev ens5\n";
    const ENCAP: &str =
        "10.201.0.0/16  encap seg6local action End.T table 100 dev ens5 scope link\n";
    const OTHER_LOCAL: &str =
        "local 10.2.64.5 dev ens5 table local proto kernel scope host src 10.2.64.5\n";
    const OWN_LOCAL: &str = "local 10.0.1.5 table local proto kernel scope host src 10.0.1.5\n";
    const OWN_MAIN: &str = "10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003\n";
    let captured = |own: &str, complete: &str| {
        let fixture = Fixture::new(512);
        let kernel = FakeKernel::new(&fixture.host);
        let mut outputs = kernel.outputs.borrow_mut();
        outputs.insert(format!("ip -4 -o {ROUTES}"), Some(own.to_owned()));
        outputs.insert(format!("ip -4 -o {COMPLETE}"), Some(complete.to_owned()));
        drop(outputs);
        let host: &Host = &fixture.host;
        host.net_state(&kernel, "ens6").map(|state| state.routes)
    };
    let refused = || Err(EniError::Unverifiable("tables"));
    assert_eq!(
        [
            captured("", NAMED),
            captured("", &format!("{NAMED}{ENCAP}")),
            captured("", ""),
            captured("", &format!("{NAMED}{OTHER_LOCAL}")),
            captured(OWN_LOCAL, NAMED),
            captured("", "blackhole 10.99.0.0/16 table 7\n"),
        ],
        [
            refused(),
            refused(),
            refused(),
            Ok(vec![]),
            Ok(vec![]),
            Ok(vec![]),
        ],
        "(the routes recorded, or the refusal) beside the named table's route, beside it and a route whose \
         encapsulation lists a table, beside empty listings; beside a local-table entry of another \
         device, beside the ENI's own local-table entry, and beside a blackhole route of table 7"
    );
    assert_eq!(
        [
            captured(OWN_MAIN, NAMED),
            captured(OWN_MAIN, &format!("{NAMED}{ENCAP}")),
            captured("", "10.200.0.0/16 via 10.2.64.1 dev table\n"),
            captured("", "10.200.0.0/16 dev ens5 proto table scope link\n"),
            captured("10.0.9.0/24 proto table scope link\n", NAMED),
            captured(OWN_MAIN, &format!("{NAMED}{OTHER_LOCAL}")),
        ],
        [
            refused(),
            refused(),
            refused(),
            refused(),
            refused(),
            Ok(listed(OWN_MAIN)),
        ],
        "(the routes recorded, or the refusal) with a main-table route in the ENI's own listing beside \
         the named table's route and beside it and the encapsulation's table; beside a route of a device \
         named `table`, beside one of a protocol named `table`, and with such a protocol's route in the \
         ENI's own listing; the control, the main-table route beside another device's local-table entry"
    );
}

/// The capture reads no route and no witness of the tables out of the
/// words behind a newline of a text `ip` prints. A label is one string of
/// the address listing: one with a newline is another label than the
/// device's name and refuses with `label`. The device name a rule selects
/// by prints as it stands in a line of the IPv4 program's rule listing,
/// and the line its second part opens, which no index leads, refuses with
/// `text`; in the IPv6 program's listing the name is one string of its
/// rule, which names no device of the capture and shows no table. A
/// link's alias is one
/// string of a member the capture does not read: with one the capture ends
/// as the control with no such text does, with `tables` beside the one
/// route of the table a host names `all` and with its routes beside a
/// route that lists its table, whatever the alias's second line holds.
#[test]
fn the_capture_reads_no_route_and_no_table_witness_behind_a_label_s_or_an_alias_s_newline() {
    const NAMED: &str = "10.200.0.0/16 via 10.2.64.1 dev ens5\n";
    const OTHER_LOCAL: &str =
        "local 10.2.64.5 dev ens5 table local proto kernel scope host src 10.2.64.5\n";
    const SELECTED: &str = "0:\tfrom all lookup local\n100:\tfrom all iif x\nthrow 10.9.0.0/16 table 7 lookup 9\n32766:\tfrom all lookup main\n32767:\tfrom all lookup default\n";
    #[derive(Clone, Copy)]
    enum Text {
        Label,
        Rule,
    }
    let aliased = |behind: &str| fake_links::ens6().alias(&format!("x\n{behind}"));
    let entry = "local 10.9.9.9 dev lo table local proto kernel scope host src 10.9.9.9";
    let captured = |text: Option<Text>, link: Option<fake_links::Link>, complete: &str| {
        let fixture = Fixture::new(512);
        let kernel = FakeKernel::new(&fixture.host);
        let mut address = fake_links::ens6_address();
        let mut outputs = kernel.outputs.borrow_mut();
        outputs.insert(format!("ip -4 -o {ROUTES}"), Some(String::new()));
        outputs.insert(format!("ip -4 -o {COMPLETE}"), Some(complete.to_owned()));
        match text {
            Some(Text::Label) => address = address.label("ens6\nnat 1 table 1"),
            Some(Text::Rule) => {
                outputs.insert(format!("ip -4 -o {RULES}"), Some(SELECTED.to_owned()));
                // The printed line of that rule cannot be cut into its members. Its JSON
                // listing holds the device's name as one string, and the fixture's other
                // device holds that name, as the device a rule selects by does.
                let name = "x\nthrow 10.9.0.0/16 table 7";
                let own = |priority, table| Rule::lookup(priority, table).protocol(2);
                let rule = Rule::lookup(100, 9).protocol(0).iif(name);
                let listed = [own(0, 255), rule, own(32766, 254), own(32767, 253)];
                let listed = fake_routes::rules_json(&listed);
                outputs.insert(fake_routes::READ4[1].to_owned(), Some(listed));
                let links = [
                    fake_links::Link::ether(5, "ens5", "0a:00:00:00:00:01").altname(name),
                    fake_links::ens6(),
                ];
                let links = fake_links::json_numeric(&links);
                outputs.insert(fake_routes::READ4[0].to_owned(), Some(links));
            }
            None => {}
        }
        drop(outputs);
        let link = link.unwrap_or_else(fake_links::ens6);
        fake_links::script_addresses(&kernel, &link, &[address]);
        let host: &Host = &fixture.host;
        host.net_state(&kernel, "ens6").map(|state| state.routes)
    };
    let text = || Err(EniError::Unverifiable("text"));
    let label = || Err(EniError::Unverifiable("label"));
    let tables = || Err(EniError::Unverifiable("tables"));
    let witnessed = format!("{NAMED}{OTHER_LOCAL}");
    assert_eq!(
        [
            captured(Some(Text::Label), None, NAMED),
            captured(Some(Text::Rule), None, NAMED),
            captured(None, Some(aliased(entry)), NAMED),
            captured(Some(Text::Label), None, &witnessed),
            captured(Some(Text::Rule), None, &witnessed),
            captured(None, Some(aliased(entry)), &witnessed),
            captured(None, None, NAMED),
            captured(None, None, &witnessed),
        ],
        [
            label(),
            text(),
            tables(),
            label(),
            text(),
            Ok(vec![]),
            tables(),
            Ok(vec![])
        ],
        "(the routes recorded, or the refusal) with the word `table` behind the label's newline, \
         behind the rule's and behind the alias's, each beside the named table's route alone and \
         beside a route that lists its table; the controls, the same listings with none of the texts"
    );
    assert_eq!(
        [
            captured(None, Some(aliased("")), NAMED),
            captured(None, Some(aliased("7: from all lookup table")), NAMED),
            captured(None, Some(aliased("")), &witnessed),
            captured(None, Some(aliased("7: from all lookup table")), &witnessed),
        ],
        [tables(), tables(), Ok(vec![]), Ok(vec![])],
        "(the routes recorded, or the refusal) with an alias whose second line is blank and one whose \
         second line an index leads, beside the named table's route alone and beside a route that lists \
         its table"
    );
    // The IPv6 program prints the device name a rule selects by as one
    // string: a local-table entry's words behind its newline are no route
    // and no witness of the tables, and the rule names no device of the
    // capture.
    let fixture = Fixture::new(512);
    let kernel = FakeKernel::new(&fixture.host);
    fixture.file(
        "proc/thread-self/net/if_inet6",
        "fe80000000000000081122fffe334455 03 40 20 80     ens6\n",
    );
    let plain = fixture.host.net_state(&kernel, "ens6");
    assert!(plain.is_ok());
    let selected = Rule::lookup(100, 7)
        .iif("x\nlocal ::1 dev lo table local proto kernel metric 0 pref medium");
    let listed = fake_routes::host_rules().into_iter().chain([selected]);
    kernel.rules6.replace(listed.collect());
    assert_eq!(fixture.host.net_state(&kernel, "ens6"), plain);
    (kernel.routes6).replace(vec![Route::to("2001:db8:9::/64").dev("ens5")]);
    let behind_a_rule = fixture.host.net_state(&kernel, "ens6");
    assert_eq!(behind_a_rule.map(|state| state.routes), tables());
}

/// The IPv6 program of a capture looks the word `all` up on its own, in
/// names files it reads on its own, so a witness among the IPv4 listings
/// says nothing of the tables the IPv6 listing holds. Where the network
/// namespace holds an IPv6 address, whose local-table entry a listing of
/// every table holds, the capture takes its IPv6 listing as of every
/// table only where one route of it stands in another table than main,
/// and refuses with `tables` where none does: beside one main-table route
/// alone, beside it with the ENI's main-table entry, beside it and a
/// route whose encapsulation holds a member `table`, and beside an empty
/// listing. The controls hold one route of the local table, the
/// loopback's entry and the ENI's own, and a host without IPv6, whose
/// capture asks for no IPv6 route. A namespace that holds no IPv6
/// address is judged by the kernel's own listing of its IPv6 routes, which
/// `a_capture_in_a_namespace_with_no_ipv6_address_asks_the_ipv6_witness_where_the_kernel_lists_an_ipv6_route`
/// holds. Each capture's IPv4 listings hold the
/// local-table entry of the ENI's IPv4 address.
#[test]
fn the_capture_judges_its_ipv6_listings_by_a_witness_of_their_own_where_the_namespace_holds_an_ipv6_address()
 {
    const LOOPBACK: &str = "00000000000000000000000000000001 01 80 10 80       lo\n";
    const LINK_LOCAL: &str = "fe80000000000000081122fffe334455 03 40 20 80     ens6\n";
    const ENCAP: &str =
        ",\"encap\":{\"encap_type\":\"seg6local\",\"action\":\"End.T\",\"table\":\"100\"}";
    let named = || Route::to("2001:db8:9::/64").dev("ens5");
    let captured = |addresses: Option<&str>, routes: Vec<Route>| {
        let fixture = Fixture::new(512);
        let kernel = FakeKernel::new(&fixture.host);
        if let Some(addresses) = addresses {
            fixture.file("proc/thread-self/net/if_inet6", addresses);
        }
        kernel.routes6.replace(routes);
        let host: &Host = &fixture.host;
        host.net_state(&kernel, "ens6").map(drop)
    };
    let refused = || Err(EniError::Unverifiable("tables"));
    let both = format!("{LOOPBACK}{LINK_LOCAL}");
    let encapsulated = Route::to("2001:db8:a::/64").ahead(ENCAP).dev("ens5");
    assert_eq!(
        [
            captured(Some(LOOPBACK), vec![named()]),
            captured(Some(&both), vec![Route::link_local("ens6"), named()]),
            captured(Some(LOOPBACK), vec![named(), encapsulated]),
            captured(Some(LOOPBACK), vec![]),
        ],
        [refused(), refused(), refused(), refused()],
        "in a namespace with an IPv6 address: beside a main-table route, beside it with the ENI's \
         main-table entry, beside it and a route whose encapsulation holds a table, and beside an \
         empty listing"
    );
    let own = vec![
        Route::link_local("ens6"),
        Route::local("fe80::811:22ff:fe33:4455", "ens6"),
        named(),
    ];
    assert_eq!(
        [
            captured(Some(LOOPBACK), vec![named(), Route::local("::1", "lo")]),
            captured(Some(&both), own),
            captured(None, vec![named()]),
        ],
        [Ok(()), Ok(()), Ok(())],
        "the controls: the loopback's local-table entry, the ENI's own; a host without IPv6"
    );
}

/// Three addresses of one network, listed in falling order: the primary
/// 10.0.1.9 and the secondaries 10.0.1.7 and 10.0.1.5.
fn three_addresses() -> String {
    listing_of(&[
        inet("10.0.1.9", 24).broadcast("10.0.1.255"),
        inet("10.0.1.7", 24)
            .broadcast("10.0.1.255")
            .flag("secondary"),
        inet("10.0.1.5", 24)
            .broadcast("10.0.1.255")
            .flag("secondary"),
    ])
}
const ADDRESSES: &str = "addr show dev ens6";
const ROUTES: &str = "route show table all dev ens6";
const COMPLETE: &str = "route show table all";
const RULES: &str = "rule show";

/// The first route release replays under a prefix route's key writes over
/// that prefix route, so that route's place decides the gateways the prefix
/// route reaches. `ip` lists a metric of zero as no metric, so a listing
/// that spells one holds two routes under the key of the prefix route of
/// 10.0.1.5/24. Each of the two holds `onlink`, so its own gateway needs no
/// route. The route to 10.0.2.0/24 is admitted when both are listed after
/// it, and refused when either is listed before it, whichever comes first.
#[test]
fn the_first_route_replayed_under_a_prefix_route_s_key_decides_its_gateways() {
    let through = "10.0.2.0/24 via 10.0.1.1\n";
    let plain = "10.0.1.0/24 via 10.0.1.1 onlink\n";
    let spelled = "10.0.1.0/24 via 10.0.1.1 metric 0 onlink\n";
    for after in [[through, plain, spelled], [through, spelled, plain]] {
        let routes = after.concat();
        assert_eq!(
            captured_routes(&address(), &routes),
            Ok(listed(&routes)),
            "{routes:?}"
        );
    }
    for before in [
        [plain, through, spelled],
        [spelled, through, plain],
        [plain, spelled, through],
    ] {
        let routes = before.concat();
        assert_eq!(
            captured_routes(&address(), &routes),
            Err(EniError::Unverifiable("routes")),
            "{routes:?}"
        );
    }
}

/// A unicast route of the device at scope link reaches the gateways its
/// network holds: a /24 route its 256 addresses, a host route its one
/// address, a /16 route every address under it, and none outside. A gateway
/// route at scope link takes a route at scope host, and of two routes to
/// one network the lookup passes over the one at scope link, under either
/// metric.
#[test]
fn a_near_route_reaches_the_gateways_its_network_holds_at_its_scope() {
    let near = "10.3.0.0/24 scope link\n10.9.9.9 scope link\n10.16.0.0/16 scope link\n";
    for (gateway, reached) in [
        ("10.3.0.1", true),
        ("10.9.9.9", true),
        ("10.16.200.1", true),
        ("10.3.1.1", false),
        ("10.9.9.8", false),
        ("10.17.0.1", false),
    ] {
        let routes = format!("{near}10.4.0.0/24 via {gateway}\n");
        let expected = if reached {
            Ok(listed(&routes))
        } else {
            Err(EniError::Unverifiable("routes"))
        };
        assert_eq!(captured_routes(&address(), &routes), expected, "{gateway}");
    }
    for (hosts, reached) in [
        ("10.9.9.9 scope link\n", false),
        ("10.9.9.9 scope link\n10.9.9.9 scope link metric 5\n", false),
        ("10.9.9.9 scope link\n10.9.9.9 scope host metric 5\n", true),
        ("10.9.9.9 scope host\n10.9.9.9 scope link metric 5\n", true),
    ] {
        let routes = format!("{hosts}10.4.0.0/24 via 10.9.9.9 scope link\n");
        let expected = if reached {
            Ok(listed(&routes))
        } else {
            Err(EniError::Unverifiable("routes"))
        };
        assert_eq!(captured_routes(&address(), &routes), expected, "{hosts:?}");
    }
}

/// Beside a main-table route of another device under the destination, type
/// of service and metric of a recorded route, release could restore the
/// recorded route only by appending it behind that route, in an order no
/// record holds, so the capture refuses beside one, whichever of its
/// recorded routes holds that key: the first or the last destination, or
/// the second metric of one destination. A host route under another
/// metric, another destination or another table stays as it is.
#[test]
fn a_host_route_under_the_key_of_any_recorded_route_refuses_the_capture() {
    let routes = "10.0.1.0/24 proto kernel scope link src 10.0.1.5\n\
                  10.4.1.0/24 via 10.0.1.1\n\
                  10.4.2.0/24 via 10.0.1.1\n\
                  10.4.2.0/24 via 10.0.1.1 metric 5\n\
                  10.4.3.0/24 via 10.0.1.1\n";
    let captured =
        |host: &str| captured_state(&[(ADDRESSES, &address()), (ROUTES, routes), (COMPLETE, host)]);
    for host in [
        "10.0.1.0/24 via 10.2.64.1 dev ens5\n",
        "10.4.1.0/24 via 10.2.64.1 dev ens5\n",
        "10.4.2.0/24 via 10.2.64.1 dev ens5\n",
        "10.4.2.0/24 via 10.2.64.1 dev ens5 metric 5\n",
        "10.4.3.0/24 via 10.2.64.1 dev ens5\n",
    ] {
        assert_eq!(
            captured(host),
            Err(EniError::Unverifiable("routes")),
            "{host}"
        );
    }
    for host in [
        "10.4.2.0/24 via 10.2.64.1 dev ens5 metric 7\n",
        "10.4.0.0/24 via 10.2.64.1 dev ens5\n",
        "10.4.2.0/24 via 10.2.64.1 dev ens5 table 9\n",
    ] {
        assert_eq!(
            captured(host).map(|state| state.routes),
            Ok(listed(routes)),
            "{host}"
        );
    }
}

/// The kernel removes a main-table route with the address its `src` names,
/// so a route of another device whose `src` is any of the device's
/// addresses refuses the capture: the first listed, the last, or one
/// between. A `src` beside those addresses, and a route of another table,
/// stay as they are.
#[test]
fn a_host_route_whose_src_is_any_address_of_the_device_refuses_the_capture() {
    let routes = "10.0.1.0/24 proto kernel scope link src 10.0.1.9\n";
    let captured = |host: &str| {
        captured_state(&[
            (ADDRESSES, &three_addresses()),
            (ROUTES, routes),
            (COMPLETE, host),
        ])
    };
    for source in ["10.0.1.9", "10.0.1.7", "10.0.1.5"] {
        let host = format!("10.50.0.0/16 via 10.2.64.1 dev ens5 src {source}\n");
        assert_eq!(
            captured(&host),
            Err(EniError::Unverifiable("routes")),
            "{source}"
        );
    }
    for host in [
        "10.50.0.0/16 via 10.2.64.1 dev ens5 src 10.0.1.8\n",
        "10.50.0.0/16 via 10.2.64.1 dev ens5 table 9 src 10.0.1.9\n",
    ] {
        assert_eq!(
            captured(host).map(|state| state.routes),
            Ok(listed(routes)),
            "{host}"
        );
    }
}

/// Release replays the main table alone, so a rule that names any of the
/// device's addresses, with or without a prefix length, refuses the
/// capture: the first listed, the last, or one between. A rule that names
/// an address beside them stays as it is.
#[test]
fn a_rule_naming_any_address_of_the_device_refuses_the_capture() {
    let routes = "10.0.1.0/24 proto kernel scope link src 10.0.1.9\n";
    let defaults = "0:\tfrom all lookup local\n32766:\tfrom all lookup main\n32767:\tfrom all lookup default\n";
    let captured = |rule: &str| {
        let rules = format!("{defaults}32765:\t{rule}\n");
        captured_state(&[
            (ADDRESSES, &three_addresses()),
            (ROUTES, routes),
            (RULES, &rules),
        ])
    };
    for rule in [
        "from 10.0.1.9 lookup 7",
        "from 10.0.1.7 lookup 7",
        "from 10.0.1.5/32 lookup 7",
        "from all to 10.0.1.9/32 lookup 7",
    ] {
        assert_eq!(
            captured(rule),
            Err(EniError::Unverifiable("rules")),
            "{rule}"
        );
    }
    assert_eq!(
        captured("from 10.0.1.8 lookup 7").map(|state| state.routes),
        Ok(listed(routes))
    );
}

/// The kernel takes a gateway that is one of the device's own addresses
/// for a route at any scope below host, so a route at scope link through
/// any of them is admitted: the first listed, the last, or one between. A
/// route at scope link through an address beside them finds only the prefix
/// route, which is no nearer than the route itself, and refuses.
#[test]
fn a_gateway_that_is_any_address_of_the_device_is_reached() {
    let prefix = "10.0.1.0/24 proto kernel scope link src 10.0.1.9\n";
    for gateway in ["10.0.1.9", "10.0.1.7", "10.0.1.5"] {
        let routes = format!("{prefix}10.4.0.0/24 via {gateway} scope link\n");
        assert_eq!(
            captured_routes(&three_addresses(), &routes),
            Ok(listed(&routes)),
            "{gateway}"
        );
    }
    let routes = format!("{prefix}10.4.0.0/24 via 10.0.1.8 scope link\n");
    assert_eq!(
        captured_routes(&three_addresses(), &routes),
        Err(EniError::Unverifiable("routes"))
    );
}

/// A vertical tab in an address's label is a raw control byte in a string
/// of the address listing, which puts the listing outside the closed form:
/// the capture refuses with `ip`. A no-break space in the label is a
/// character of the string, and the label is then another than the
/// device's name: `label`. In the listing's device name the vertical tab
/// is such a raw control byte as well, and the no-break space makes the
/// name another device's than the one the capture asked for: `ip` for
/// both. In a route's line each is whitespace this read
/// would end a word at, where `ip` ends none: `routes`.
#[test]
fn a_vertical_tab_in_an_address_label_or_a_route_line_refuses_the_capture() {
    let prefix = "10.0.1.0/24 proto kernel scope link src 10.0.1.5\n";
    for (space, refusal) in [('\u{b}', "ip"), ('\u{a0}', "label")] {
        let labeled = inet("10.0.1.5", 24)
            .broadcast("10.0.1.255")
            .label(&format!("{space}ens6"));
        assert_eq!(
            captured_routes(&listing_of(&[labeled]), prefix),
            Err(EniError::Unverifiable(refusal)),
            "{space:?}"
        );
        let mut named = fake_links::ens6();
        named.name = format!("en{space}s6");
        let listing =
            fake_links::addressed(&named, &[inet("10.0.1.5", 24).broadcast("10.0.1.255")]);
        assert_eq!(
            captured_routes(&listing, prefix),
            Err(EniError::Unverifiable("ip")),
            "{space:?} in the device's name"
        );
        let routes = format!("{prefix}10.9.0.0/16 via 10.0.1.1 proto{space}static\n");
        assert_eq!(
            captured_routes(&address(), &routes),
            Err(EniError::Unverifiable("routes")),
            "{space:?}"
        );
    }
}

/// A character outside ASCII that is no whitespace is part of its word. A
/// route whose protocol name holds one is recorded with it, and the lines
/// beside it are read as in a listing of ASCII characters.
#[test]
fn a_character_outside_ascii_in_a_word_leaves_the_capture_as_it_is() {
    let routes = "10.0.1.0/24 proto kernel scope link src 10.0.1.5\n\
                  10.9.0.0/16 via 10.0.1.1 proto caf\u{e9}\n\
                  10.4.0.0/24 via 10.0.1.1\n";
    let state = captured_state(&[(ADDRESSES, &address()), (ROUTES, routes)]).unwrap();
    assert_eq!(state.addresses, ["10.0.1.5/24 brd 10.0.1.255"]);
    assert_eq!(state.routes, listed(routes));
}

/// A line ends at its newline, and a carriage return before the newline is
/// whitespace at the line's end. A listing whose lines end in both, with a
/// line of spaces between them, is captured as the same listing with
/// newlines alone.
#[test]
fn a_carriage_return_before_a_newline_leaves_the_capture_as_it_is() {
    let routes = "10.0.1.0/24 proto kernel scope link src 10.0.1.5\n10.9.0.0/16 via 10.0.1.1\n";
    let rules = "0:\tfrom all lookup local\n32766:\tfrom all lookup main\n";
    let unix = captured_state(&[(ADDRESSES, &address()), (ROUTES, routes), (RULES, rules)]);
    let returned = |text: &str| text.replace('\n', "\r\n");
    let dos = captured_state(&[
        (ADDRESSES, &address()),
        (ROUTES, &format!("{}   \r\n", returned(routes))),
        (RULES, &returned(rules)),
    ]);
    assert_eq!(
        unix.as_ref().map(|state| &state.routes),
        Ok(&listed(routes))
    );
    assert_eq!(dos, unix);
}

/// The label is judged ahead of every other member of an address: an
/// address with no label, or with another device's, refuses with `label`,
/// with a local address or without one. Under the device's own label an
/// address with no local address refuses with `addresses`.
#[test]
fn an_address_with_no_local_member_or_another_label_refuses_the_capture() {
    let prefix = "10.0.1.0/24 proto kernel scope link src 10.0.1.5\n";
    for (address, refusal) in [
        (inet("10.0.1.5", 24).unaddressed(), "addresses"),
        (inet("10.0.1.5", 24).unaddressed().unlabeled(), "label"),
        (inet("10.0.1.5", 24).unlabeled(), "label"),
        (inet("10.0.1.5", 24).label("ens7"), "label"),
    ] {
        assert_eq!(
            captured_routes(&listing_of(std::slice::from_ref(&address)), prefix),
            Err(EniError::Unverifiable(refusal)),
            "{address:?}"
        );
    }
}

/// A route of the device names its gateway as an address `ip route
/// replace` takes back. A gateway that is no IPv4 address, or no IPv6
/// address after `inet6`, refuses the capture, and `onlink`, which spares a
/// gateway its route, does not admit one.
#[test]
fn a_route_through_a_gateway_that_is_no_address_refuses_the_capture() {
    let prefix = "10.0.1.0/24 proto kernel scope link src 10.0.1.5\n";
    for gateway in ["10.0.1.1", "10.0.1.1 onlink", "inet6 fe80::1"] {
        let routes = format!("{prefix}10.9.0.0/16 via {gateway}\n");
        assert_eq!(
            captured_routes(&address(), &routes),
            Ok(listed(&routes)),
            "{gateway}"
        );
    }
    for gateway in [
        "10.0.1",
        "10.0.1 onlink",
        "gateway onlink",
        "inet6 fe80::zz",
        "inet6 10.0.1.1 onlink",
    ] {
        let routes = format!("{prefix}10.9.0.0/16 via {gateway}\n");
        assert_eq!(
            captured_routes(&address(), &routes),
            Err(EniError::Unverifiable("routes")),
            "{gateway}"
        );
    }
}

/// The device's prefix route and a route through the gateway 10.0.1.1,
/// which that prefix route holds.
const THROUGH_PREFIX: &str =
    "10.0.1.0/24 proto kernel scope link src 10.0.1.5\n10.0.2.0/24 via 10.0.1.1\n";

/// The routes captured for `ens6` when `ip` lists `addresses`, by device
/// `routes`, and in the complete listing `host`.
fn captured_beside(addresses: &str, routes: &str, host: &str) -> Result<Vec<String>, EniError> {
    captured_state(&[(ADDRESSES, addresses), (ROUTES, routes), (COMPLETE, host)])
        .map(|state| state.routes)
}

/// A `blackhole`, `unreachable`, `prohibit` or `throw` route belongs to no
/// device and stays through the bind. The kernel's lookup of a gateway
/// returns such a route of the main table before it compares devices, so
/// one with no type of service at scope link or host under a longer prefix
/// than the prefix route refuses the gateway at release. A route with an
/// `encap` block lists the block's `tos` and refuses all the same. The
/// kernel reads the local table before the main table: a device-less route
/// of the local table refuses the gateway under the prefix route's own
/// prefix at a higher metric, and, on a host that has held a policy rule,
/// under a shorter prefix. A `throw` route of the local table refuses the
/// gateway on a host that has held no policy rule, where the lookup reads
/// both tables as one. The listing does not show which host it is, so the
/// capture must refuse each of these states. Release assigns an address
/// after a device-less route of the local table that stays under that
/// address at metric 0, and the lookup returns the earlier entry, so such a
/// route at an adequate scope also refuses a gateway that is the device's
/// own address.
#[test]
fn the_capture_refuses_a_gateway_whose_lookup_returns_a_device_less_route() {
    let admitted: Vec<&str> = [
        "blackhole 10.0.1.0/28 scope link\n",
        "blackhole 10.0.1.0/28 scope host\n",
        "unreachable 10.0.1.0/28 scope link\n",
        "prohibit 10.0.1.0/28 scope link\n",
        "throw 10.0.1.0/28 scope link\n",
        "blackhole 10.0.1.0/28  encap ip id 5 src 0.0.0.0 dst 192.0.2.1 ttl 0 tos 0 scope link\n",
        "blackhole 10.0.1.0/28 table local scope link\n",
        "blackhole 10.0.1.0/24 table local scope link metric 5\n",
        "blackhole 10.0.0.0/16 table local scope link\n",
        "throw 10.0.1.0/28 table local scope link\n",
    ]
    .into_iter()
    .filter(|host| {
        captured_beside(&address(), THROUGH_PREFIX, host) != Err(EniError::Unverifiable("routes"))
    })
    .collect();
    assert!(admitted.is_empty(), "the capture admitted {admitted:#?}");
    for (own, host) in [
        (
            "10.0.3.0/24 via 10.0.1.5 scope link\n",
            "blackhole 10.0.1.5 table local scope host\n",
        ),
        (
            "10.0.3.0/24 via 10.0.1.5\n",
            "blackhole 10.0.1.5 table local scope host\n",
        ),
        (
            "10.0.3.0/24 via 10.0.1.5\n",
            "blackhole 10.0.1.5 table local scope link\n",
        ),
    ] {
        assert_eq!(
            captured_beside(&address(), own, host),
            Err(EniError::Unverifiable("routes")),
            "{own:?} beside {host:?}"
        );
    }
}

/// The states beside those, whose replay the kernel takes. The lookup of
/// the gateway passes over a device-less route at the default scope or at
/// scope site, in either table, one with a type of service, and one of a
/// table the default rules do not read. It returns the prefix route before
/// a main-table device-less route under a shorter prefix or under the
/// prefix route's own prefix at a higher metric, and it passes over a
/// multicast route of another device. The kernel takes a gateway that is
/// one of the device's addresses beside a main-table device-less route that
/// holds it, and beside a local-table one under a shorter prefix, a higher
/// metric or a scope the lookup passes over.
#[test]
fn the_capture_admits_a_gateway_whose_lookup_passes_over_a_device_less_route() {
    for host in [
        "blackhole 10.0.1.0/28\n",
        "blackhole 10.0.0.0/8\n",
        "blackhole 10.0.1.0/28 scope site\n",
        "blackhole 10.0.1.0/28 table local\n",
        "blackhole 10.0.1.0/28 table local scope site\n",
        "blackhole 10.0.1.0/28 tos 0x10 scope link\n",
        "blackhole 10.0.1.0/28 table 100 scope link\n",
        "blackhole 10.0.0.0/16 scope link\n",
        "blackhole 10.0.1.0/24 scope link metric 5\n",
        "multicast 10.0.1.0/28 dev ens5 scope link\n",
    ] {
        assert_eq!(
            captured_beside(&address(), THROUGH_PREFIX, host),
            Ok(listed(THROUGH_PREFIX)),
            "{host}"
        );
    }
    let own = "10.0.3.0/24 via 10.0.1.5 scope link\n";
    for host in [
        "blackhole 10.0.1.0/28 scope link\n",
        "blackhole 10.0.1.5 scope host\n",
        "blackhole 10.0.1.4/30 table local scope host\n",
        "blackhole 10.0.1.5 table local scope host metric 5\n",
        "blackhole 10.0.1.5 table local scope link\n",
    ] {
        assert_eq!(
            captured_beside(&address(), own, host),
            Ok(listed(own)),
            "{host}"
        );
    }
}

/// The kernel derives a `broadcast` entry of the local table, at scope
/// link, for each address's `broadcast` and, below a /31 prefix, for the last
/// address of its prefix. Its lookup of a gateway returns that entry before
/// every main-table route and refuses the gateway. Release assigns the
/// addresses before it replays a route, so the capture must refuse a
/// gateway at the `broadcast` of a primary or a secondary address, at the last
/// address of a prefix whose `broadcast` is another address or whose address
/// holds `noprefixroute`, and at one a listed unicast /32 of scope link
/// also holds. Release assigns the addresses in listed order, so the entry
/// for an address's `broadcast` stands before the own entry of a later address
/// under it, and the capture must refuse a gateway at that later address.
#[test]
fn the_capture_refuses_a_gateway_at_a_broadcast_address_of_the_device() {
    let other_brd = listing_of(&[inet("10.0.1.5", 24).broadcast("10.0.1.200")]);
    let secondary = listing_of(&[
        inet("10.0.1.5", 24).broadcast("10.0.1.255"),
        inet("10.0.1.7", 24)
            .broadcast("10.0.1.100")
            .flag("secondary"),
    ]);
    let no_prefix_route = listing_of(&[inet("10.0.1.5", 24).flag("noprefixroute")]);
    let brd_before_address = listing_of(&[
        inet("10.0.1.5", 24).broadcast("10.0.1.7"),
        inet("10.0.1.7", 24)
            .broadcast("10.0.1.255")
            .flag("secondary"),
    ]);
    let states = [
        (&address(), "10.0.2.0/24 via 10.0.1.255\n"),
        (
            &address(),
            "10.0.1.255 scope link\n10.0.2.0/24 via 10.0.1.255\n",
        ),
        (&other_brd, "10.0.2.0/24 via 10.0.1.200\n"),
        (&other_brd, "10.0.2.0/24 via 10.0.1.255\n"),
        (&secondary, "10.0.2.0/24 via 10.0.1.100\n"),
        (
            &no_prefix_route,
            "10.0.1.0/24 scope link\n10.0.2.0/24 via 10.0.1.255\n",
        ),
    ];
    let admitted: Vec<&str> = states
        .into_iter()
        .filter(|(addresses, routes)| {
            captured_routes(addresses, routes) != Err(EniError::Unverifiable("routes"))
        })
        .map(|(_, routes)| routes)
        .collect();
    assert!(admitted.is_empty(), "the capture admitted {admitted:#?}");
    let down = [
        (ADDRESSES, brd_before_address.as_str()),
        (ROUTES, "10.0.3.0/24 via 10.0.1.7\n"),
    ];
    assert_eq!(
        captured_at("0x1002\n", &down).map(|state| state.routes),
        Err(EniError::Unverifiable("routes")),
        "on a link that is down: a gateway at an address under an earlier address's brd"
    );
}

/// The states beside those, whose replay the kernel takes: a gateway at the
/// first address of the prefix, for which the kernel derives no entry; a
/// gateway route of scope link, whose lookup takes scope host and passes
/// over the `broadcast` entry to a unicast route of scope host; and a
/// gateway at the second address of a /31 prefix, which has no broadcast
/// address; and a gateway at the last address of a prefix in 0.0.0.0/8, for
/// which the kernel derives no entry. Where an earlier address's `broadcast` is a
/// later address of the device, a gateway route of scope link through that
/// address passes over the `broadcast` entry, the earlier address stays a
/// gateway, and with the two addresses listed the other way the address's
/// own entry stands first.
#[test]
fn the_capture_admits_a_gateway_beside_the_broadcast_addresses_of_the_device() {
    let other_brd = listing_of(&[inet("10.0.1.5", 24).broadcast("10.0.1.200")]);
    let pair = listing_of(&[inet("10.0.3.0", 31)]);
    let wide = listing_of(&[inet("10.0.1.5", 4)]);
    let brd_before_address = listing_of(&[
        inet("10.0.1.5", 24).broadcast("10.0.1.7"),
        inet("10.0.1.7", 24)
            .broadcast("10.0.1.255")
            .flag("secondary"),
    ]);
    let address_before_brd = listing_of(&[
        inet("10.0.1.7", 24).broadcast("10.0.1.255"),
        inet("10.0.1.5", 24).broadcast("10.0.1.7").flag("secondary"),
    ]);
    for (addresses, routes) in [
        (&brd_before_address, "10.0.4.0/24 via 10.0.1.7 scope link\n"),
        (&brd_before_address, "10.0.5.0/24 via 10.0.1.5\n"),
        (&address_before_brd, "10.0.3.0/24 via 10.0.1.7\n"),
    ] {
        let listings = [(ADDRESSES, addresses.as_str()), (ROUTES, routes)];
        let down = captured_at("0x1002\n", &listings);
        assert_eq!(
            down.map(|state| state.routes),
            Ok(listed(routes)),
            "on a link that is down: {routes:?}"
        );
    }
    for (addresses, routes) in [
        (&other_brd, "10.0.2.0/24 via 10.0.1.0\n"),
        (
            &address(),
            "10.0.1.255 scope host\n10.0.2.0/24 via 10.0.1.255 scope link\n",
        ),
        (&pair, "10.0.2.0/24 via 10.0.3.1\n"),
        (
            &wide,
            "15.255.255.255 scope link\n10.0.2.0/24 via 15.255.255.255\n",
        ),
    ] {
        assert_eq!(
            captured_routes(addresses, routes),
            Ok(listed(routes)),
            "{routes:?}"
        );
    }
}

#[test]
fn the_capture_reads_a_rule_line_that_holds_the_word_inet_as_a_rule() {
    let rules = |rule| [LOCAL_RULE, rule, MAIN_RULE, DEFAULT_RULE];
    assert_eq!(
        captured_under(THROUGH_PREFIX, &rules("100:\tfrom all lookup inet"), ""),
        Ok(listed(THROUGH_PREFIX)),
        "a rule that reads a table the host names inet"
    );
    assert_eq!(
        captured_under(
            THROUGH_PREFIX,
            &rules("100:\tfrom all iif ens6 lookup inet"),
            ""
        ),
        Err(EniError::Unverifiable("rules")),
        "such a rule that names the device"
    );
}

#[test]
fn the_capture_admits_an_onlink_gateway_that_is_no_address_and_no_broadcast_address_of_the_device()
{
    let outside = "10.8.1.0/24 via 10.0.3.6 onlink\n";
    assert_eq!(captured_routes(&address(), outside), Ok(listed(outside)));
    for gateway in ["10.0.1.5", "10.0.1.255"] {
        let route = format!("10.8.1.0/24 via {gateway} onlink\n");
        assert_eq!(
            captured_routes(&address(), &route),
            Err(EniError::Unverifiable("routes")),
            "{route}"
        );
    }
    let local = "local 10.0.3.6 dev ens5 table local proto kernel scope host src 10.0.3.6\n";
    let broadcast =
        "broadcast 10.0.3.6 dev ens5 table local proto kernel scope link src 10.0.3.5\n";
    let wide = "local 10.0.3.0/24 dev lo table local proto kernel scope host src 10.0.3.1\n";
    let hidden = "blackhole 10.0.3.6 table local\n";
    let later = "blackhole 10.0.3.6 table local metric 5\n";
    let main = "local 10.0.3.6 dev ens5 scope host\n";
    for held in [
        local.to_owned(),
        broadcast.to_owned(),
        wide.to_owned(),
        format!("{local}{later}"),
        main.to_owned(),
    ] {
        assert_eq!(
            captured_beside(&address(), outside, &held),
            Err(EniError::Unverifiable("routes")),
            "an onlink gateway under another device's entry that the kernel reads with the local table: {held}"
        );
    }
    for free in [
        local.replace("10.0.3.6", "10.0.3.7"),
        broadcast.replace("10.0.3.6", "10.0.3.7"),
        wide.replace("/24", "/30"),
        hidden.to_owned(),
        format!("{wide}{hidden}"),
        "10.0.3.0/24 dev ens5 proto kernel scope link src 10.0.3.5\n".to_owned(),
        "local default dev lo table 100 scope host\n".to_owned(),
    ] {
        assert_eq!(
            captured_beside(&address(), outside, &free),
            Ok(listed(outside)),
            "an onlink gateway that the local table leaves a unicast address: {free}"
        );
    }
    let beside = "local 10.0.1.1 dev ens5 table local proto kernel scope host src 10.0.1.1\n";
    assert_eq!(
        captured_beside(&address(), THROUGH_PREFIX, beside),
        Ok(listed(THROUGH_PREFIX)),
        "a gateway without onlink under another device's entry of the local table: {beside}"
    );
}

#[test]
fn the_capture_refuses_an_up_device_with_an_address_at_a_broadcast_address_of_another() {
    let overlap = listing_of(&[
        inet("10.0.1.5", 24),
        inet("10.0.2.5", 24),
        inet("10.0.1.6", 24).broadcast("10.0.2.5").flag("secondary"),
    ]);
    let secondary_first = "\
        10.0.1.0/24 proto kernel scope link src 10.0.1.5 \n\
        local 10.0.1.5 table local proto kernel scope host src 10.0.1.5 \n\
        local 10.0.1.6 table local proto kernel scope host src 10.0.1.5 \n\
        broadcast 10.0.1.255 table local proto kernel scope link src 10.0.1.5 \n\
        broadcast 10.0.2.5 table local proto kernel scope link src 10.0.1.5 \n\
        local 10.0.2.5 table local proto kernel scope host src 10.0.2.5 \n";
    let as_listed = "\
        10.0.1.0/24 proto kernel scope link src 10.0.1.5 \n\
        10.0.2.0/24 proto kernel scope link src 10.0.2.5 \n\
        local 10.0.1.5 table local proto kernel scope host src 10.0.1.5 \n\
        local 10.0.1.6 table local proto kernel scope host src 10.0.1.5 \n\
        broadcast 10.0.1.255 table local proto kernel scope link src 10.0.1.5 \n\
        local 10.0.2.5 table local proto kernel scope host src 10.0.2.5 \n\
        broadcast 10.0.2.5 table local proto kernel scope link src 10.0.1.5 \n\
        broadcast 10.0.2.255 table local proto kernel scope link src 10.0.2.5 \n";
    let down = "\
        local 10.0.1.5 table local proto kernel scope host src 10.0.1.5 \n\
        local 10.0.1.6 table local proto kernel scope host src 10.0.1.5 \n\
        local 10.0.2.5 table local proto kernel scope host src 10.0.2.5 \n";
    let brd_before_address = listing_of(&[
        inet("10.0.1.5", 24).broadcast("10.0.1.7"),
        inet("10.0.1.7", 24)
            .broadcast("10.0.1.255")
            .flag("secondary"),
    ]);
    let address_before_brd = listing_of(&[
        inet("10.0.1.7", 24).broadcast("10.0.1.255"),
        inet("10.0.1.5", 24).broadcast("10.0.1.7").flag("secondary"),
    ]);
    let last_of_a_prefix = listing_of(&[inet("10.0.1.65", 26), inet("10.0.1.127", 24)]);
    let one_local_twice = listing_of(&[
        inet("10.0.1.5", 24).broadcast("10.0.1.5"),
        inet("10.0.1.5", 25),
    ]);
    let refused = [
        (&overlap, secondary_first),
        (&overlap, as_listed),
        (&brd_before_address, ""),
        (&brd_before_address, "10.0.4.0/24 via 10.0.1.7 scope link\n"),
        (&brd_before_address, "10.0.5.0/24 via 10.0.1.5\n"),
        (&brd_before_address, "10.0.3.0/24 via 10.0.1.7\n"),
        (&address_before_brd, "10.0.3.0/24 via 10.0.1.7\n"),
        (&last_of_a_prefix, ""),
        (&one_local_twice, ""),
    ];
    for (addresses, routes) in refused {
        assert_eq!(
            captured_state(&[(ADDRESSES, addresses.as_str()), (ROUTES, routes)]),
            Err(EniError::Unverifiable("broadcast")),
            "{addresses}{routes}"
        );
    }
    let held = captured_at("0x1002\n", &[(ADDRESSES, overlap.as_str()), (ROUTES, down)]);
    assert_eq!(
        held.map(|state| (state.up, state.routes)),
        Ok((false, vec![]))
    );
    let own_brd = listing_of(&[inet("10.0.1.5", 24).broadcast("10.0.1.5")]);
    let free_brd = listing_of(&[
        inet("10.0.1.5", 24).broadcast("10.0.2.5"),
        inet("10.0.2.6", 24),
    ]);
    for addresses in [&own_brd, &free_brd] {
        assert_eq!(captured_routes(addresses, ""), Ok(vec![]), "{addresses}");
    }
}

/// The routes captured for `ens6` with the fixture's one address when `ip`
/// lists by device `routes`, in the complete listing `host`, and the rules
/// `rules`, one per line in the kernel's order.
fn captured_under(routes: &str, rules: &[&str], host: &str) -> Result<Vec<String>, EniError> {
    let rules: String = rules.iter().map(|rule| format!("{rule}\n")).collect();
    captured_state(&[
        (ADDRESSES, &address()),
        (ROUTES, routes),
        (COMPLETE, host),
        (RULES, &rules),
    ])
    .map(|state| state.routes)
}

const LOCAL_RULE: &str = "0:\tfrom all lookup local";
const MAIN_RULE: &str = "32766:\tfrom all lookup main";
const DEFAULT_RULE: &str = "32767:\tfrom all lookup default";

/// The kernel looks a gateway up through the policy rules in order, with no
/// source address and the gateway as destination. A rule before the one
/// that reads the main table ends the lookup when it matches and its action
/// is `prohibit`, `unreachable`, `blackhole` or a `goto` past the main
/// rule, and when the table it reads holds a device-less route over the
/// gateway at scope link, under any prefix length. A `from` prefix matches
/// when it holds 0.0.0.0, and `not` turns a rule that names another prefix
/// into one that matches. A table the host names `nop` is read as any other
/// table. `ip` ends a word at ASCII whitespace alone, so a
/// `proto` name that holds a no-break space is one word and the rule before
/// it keeps its action. A route with an `encap` block counts in the table
/// it lists. The lookup also fails when no rule reads the main table whole,
/// and when the host holds no rule at all. A rule before the local table's
/// ends the lookup of a gateway that is the device's own address, and with
/// no rule for the local table such a gateway needs a main-table route: a
/// /32 address has none, and the prefix route of another stands at scope
/// link, which the lookup of a link-scope gateway route passes over. A
/// rule that reads the main table before the local table's rule ends the
/// lookup of such a gateway when the main table holds a device-less or a
/// multicast route over it at scope host. The rules stay through the bind,
/// so the capture must refuse each of these states.
#[test]
fn the_capture_refuses_a_gateway_whose_lookup_a_rule_ends() {
    let table = "blackhole 10.0.1.0/28 table 100 scope link\n";
    let before_main: [(&str, &str); 17] = [
        ("100:\tfrom all to 10.0.1.0/28 prohibit", ""),
        (
            "100:\tfrom all prohibit proto lookup\u{a0}main\u{a0}proto\u{a0}x",
            "",
        ),
        ("100:\tfrom all to 10.0.1.0/28 unreachable", ""),
        ("100:\tfrom all to 10.0.1.0/28 blackhole", ""),
        ("100:\tfrom all prohibit", ""),
        ("100:\tfrom 0.0.0.0/8 prohibit", ""),
        ("100:\tnot from all to 10.0.5.0/24 blackhole", ""),
        ("100:\tnot from 10.9.0.0/16 blackhole", ""),
        ("100:\tfrom all to 10.0.1.0/28 iif lo blackhole", ""),
        ("100:\tfrom all goto 32767", ""),
        ("100:\tfrom all lookup 100", table),
        ("100:\tfrom all to 10.0.1.0/24 lookup 100", table),
        (
            "100:\tfrom all lookup 100",
            "blackhole 10.0.0.0/16 table 100 scope link\n",
        ),
        (
            "100:\tfrom all lookup default",
            "blackhole 10.0.1.0/28 table default scope link\n",
        ),
        (
            "100:\tfrom all lookup nop",
            "blackhole 10.0.1.0/28 table nop scope link\n",
        ),
        (
            "100:\tnot from all to 10.0.5.0/24 lookup 100 proto static",
            table,
        ),
        (
            "100:\tfrom all lookup 100",
            "blackhole 10.0.0.0/16  encap ip id 5 src 0.0.0.0 dst 192.0.2.1 ttl 0 tos 0 table 100 scope link\n",
        ),
    ];
    let admitted: Vec<&str> = before_main
        .into_iter()
        .filter(|(rule, host)| {
            let rules = [LOCAL_RULE, rule, MAIN_RULE, DEFAULT_RULE];
            captured_under(THROUGH_PREFIX, &rules, host) != Err(EniError::Unverifiable("routes"))
        })
        .map(|(rule, _)| rule)
        .collect();
    assert!(admitted.is_empty(), "the capture admitted {admitted:#?}");
    let unread: [&[&str]; 3] = [
        &[],
        &[LOCAL_RULE, DEFAULT_RULE],
        &[
            LOCAL_RULE,
            "32766:\tfrom all lookup main suppress_prefixlength 24",
            DEFAULT_RULE,
        ],
    ];
    for rules in unread {
        assert_eq!(
            captured_under(THROUGH_PREFIX, rules, ""),
            Err(EniError::Unverifiable("routes")),
            "{rules:?}"
        );
    }
    let own = "10.0.3.0/24 via 10.0.1.5 scope link\n";
    let moved = [
        "100:\tfrom all to 10.0.1.0/28 prohibit",
        "32765:\tfrom all lookup local",
        MAIN_RULE,
        DEFAULT_RULE,
    ];
    let no_local: [&[&str]; 3] = [&moved, &[], &[MAIN_RULE, DEFAULT_RULE]];
    for rules in no_local {
        assert_eq!(
            captured_under(own, rules, ""),
            Err(EniError::Unverifiable("routes")),
            "{rules:?}"
        );
    }
    let alone = listing_of(&[
        inet("10.0.1.5", 24).broadcast("10.0.1.255"),
        inet("10.0.7.7", 32),
    ]);
    let captured = captured_state(&[
        (ADDRESSES, &alone),
        (ROUTES, "10.0.4.0/24 via 10.0.7.7\n"),
        (RULES, &format!("{MAIN_RULE}\n{DEFAULT_RULE}\n")),
    ]);
    assert_eq!(
        captured.map(|state| state.routes),
        Err(EniError::Unverifiable("routes")),
        "a /32 address with no rule for the local table"
    );
    let moved_local = "32765:\tfrom all lookup local";
    let main_first: [&str; 2] = [
        "100:\tfrom all to 10.0.1.0/24 lookup main",
        "100:\tfrom all lookup main suppress_prefixlength 0",
    ];
    let beside = format!("multicast 10.0.1.4/30 scope host\n{own}");
    for rule in main_first {
        let rules = [rule, moved_local, MAIN_RULE, DEFAULT_RULE];
        for (routes, host) in [
            (own, "blackhole 10.0.1.5 scope host\n"),
            (beside.as_str(), ""),
        ] {
            assert_eq!(
                captured_under(routes, &rules, host),
                Err(EniError::Unverifiable("routes")),
                "{rule}: {routes:?} beside {host:?}"
            );
        }
    }
}

/// The capture reads a rule's `not`, `from`, `to` and action, and counts a
/// rule with any other selector as one that matches. The kernel takes the
/// gateway under a rule that selects by mark, and under a `goto` that lands
/// on the main rule; the capture refuses both, since it reads neither the
/// mark nor the target. The kernel also takes the gateway at a lookup of
/// the main table that passes over short prefixes, ahead of a rule that
/// ends every lookup; the capture does not read what that lookup passes
/// over, goes on to the rule behind it and refuses.
#[test]
fn the_capture_refuses_a_gateway_under_a_rule_it_does_not_read() {
    let unread: [&[&str]; 3] = [
        &["100:\tfrom all to 10.0.1.0/28 fwmark 0x1 blackhole"],
        &["100:\tfrom all goto 32766"],
        &[
            "100:\tfrom all lookup main suppress_prefixlength 0",
            "200:\tfrom all prohibit",
        ],
    ];
    for between in unread {
        let rules = [&[LOCAL_RULE], between, &[MAIN_RULE, DEFAULT_RULE]].concat();
        assert_eq!(
            captured_under(THROUGH_PREFIX, &rules, ""),
            Err(EniError::Unverifiable("routes")),
            "{between:?}"
        );
    }
}

/// The states beside those, whose replay the kernel takes. A rule does not
/// match the lookup when its `from` prefix holds no 0.0.0.0 or its `to`
/// prefix does not hold the gateway. A table a rule reads passes the lookup
/// on when its device-less route lies at the default scope or is a `throw`,
/// when it holds a route of another device, and when the route lies in
/// another table. A rule listed after the one that reads the main table is
/// never read, and a lookup of the main table that passes over short
/// prefixes takes the /24 prefix route. A gateway that is the device's own
/// address is taken at the local table's rule, wherever it is listed, when
/// no rule before it matches, and whatever rule follows it. With no rule
/// for the local table, the address's prefix route reaches it for a gateway
/// route at the default scope. A rule `from all to <prefix> lookup main`
/// takes a gateway its prefix holds through the prefix route, whatever rule
/// follows it, and a lookup of the main table that finds no entry at scope
/// host leaves a gateway at the device's own address to the local table's
/// rule behind it. Such a rule is enough with no rule `from all lookup
/// main` behind it, and a rule `from all to <prefix> lookup local` takes a
/// gateway at the device's own address in the same way. A `nop` rule passes
/// the lookup on, and a rule's
/// `realms` and `proto` words leave it the lookup it is. A `broadcast`
/// entry lies in the local table, so a gateway at the device's broadcast
/// address is taken through the prefix route when no rule reads the local
/// table before the main table.
#[test]
fn the_capture_admits_a_gateway_whose_lookup_passes_the_rules() {
    let table = "blackhole 10.0.1.0/28 table 100 scope link\n";
    let before_main: [(&str, &str); 8] = [
        ("100:\tfrom 10.9.0.0/16 prohibit", ""),
        ("100:\tfrom all to 10.0.5.0/24 blackhole", ""),
        ("100:\tfrom 10.9.0.0/16 lookup 100", table),
        ("100:\tfrom all to 10.0.5.0/24 lookup 100", table),
        (
            "100:\tfrom all lookup 100",
            "blackhole 10.0.1.0/28 table 100\n",
        ),
        (
            "100:\tfrom all lookup 100",
            "throw 10.0.1.0/28 table 100 scope link\n",
        ),
        (
            "100:\tfrom all lookup 100",
            "multicast 10.0.1.0/28 dev ens5 table 100 scope link\n",
        ),
        (
            "100:\tfrom all lookup 100",
            "blackhole 10.0.1.0/28 table 101 scope link\n",
        ),
    ];
    for (rule, host) in before_main {
        let rules = [LOCAL_RULE, rule, MAIN_RULE, DEFAULT_RULE];
        assert_eq!(
            captured_under(THROUGH_PREFIX, &rules, host),
            Ok(listed(THROUGH_PREFIX)),
            "{rule} beside {host:?}"
        );
    }
    let after_main: [(&[&str], &str); 4] = [
        (&[LOCAL_RULE, MAIN_RULE, DEFAULT_RULE], table),
        (
            &[
                LOCAL_RULE,
                MAIN_RULE,
                DEFAULT_RULE,
                "40000:\tfrom all to 10.0.1.0/28 blackhole",
            ],
            "",
        ),
        (
            &[
                LOCAL_RULE,
                MAIN_RULE,
                DEFAULT_RULE,
                "40000:\tfrom all lookup 100",
            ],
            table,
        ),
        (
            &[
                LOCAL_RULE,
                "32764:\tfrom all lookup main suppress_prefixlength 0",
                "32765:\tnot from all fwmark 0xca6c lookup 51820",
                MAIN_RULE,
                DEFAULT_RULE,
            ],
            "default dev wg0 table 51820 scope link\n",
        ),
    ];
    for (rules, host) in after_main {
        assert_eq!(
            captured_under(THROUGH_PREFIX, rules, host),
            Ok(listed(THROUGH_PREFIX)),
            "{rules:?} beside {host:?}"
        );
    }
    let own = "10.0.3.0/24 via 10.0.1.5 scope link\n";
    let rules = [
        LOCAL_RULE,
        "100:\tfrom all to 10.0.1.0/28 blackhole",
        MAIN_RULE,
        DEFAULT_RULE,
    ];
    assert_eq!(captured_under(own, &rules, ""), Ok(listed(own)));
    let moved = [
        "100:\tfrom 10.9.0.0/16 prohibit",
        "32765:\tfrom all lookup local",
        MAIN_RULE,
        DEFAULT_RULE,
    ];
    assert_eq!(captured_under(own, &moved, ""), Ok(listed(own)));
    let through_prefix = "10.0.4.0/24 via 10.0.1.5\n";
    assert_eq!(
        captured_under(through_prefix, &[MAIN_RULE, DEFAULT_RULE], ""),
        Ok(listed(through_prefix))
    );
    let passed: [&[&str]; 5] = [
        &[
            LOCAL_RULE,
            "100:\tfrom all to 10.0.1.0/24 lookup main",
            "200:\tfrom all prohibit",
            MAIN_RULE,
            DEFAULT_RULE,
        ],
        &[
            LOCAL_RULE,
            "100:\tfrom all to 10.0.1.0/24 lookup main",
            DEFAULT_RULE,
        ],
        &[LOCAL_RULE, "100:\tfrom all nop", MAIN_RULE, DEFAULT_RULE],
        &[
            LOCAL_RULE,
            "100:\tfrom all lookup main realms 1",
            "200:\tfrom all prohibit",
            MAIN_RULE,
            DEFAULT_RULE,
        ],
        &[
            LOCAL_RULE,
            "101:\tfrom all lookup main suppress_prefixlength 0 realms 3/4 proto static",
            MAIN_RULE,
            DEFAULT_RULE,
        ],
    ];
    for rules in passed {
        assert_eq!(
            captured_under(THROUGH_PREFIX, rules, ""),
            Ok(listed(THROUGH_PREFIX)),
            "{rules:?}"
        );
    }
    let at_broadcast = "10.0.2.0/24 via 10.0.1.255\n";
    let local_unread: [&[&str]; 2] = [
        &[MAIN_RULE, DEFAULT_RULE],
        &[MAIN_RULE, DEFAULT_RULE, "32767:\tfrom all lookup local"],
    ];
    for rules in local_unread {
        assert_eq!(
            captured_under(at_broadcast, rules, ""),
            Ok(listed(at_broadcast)),
            "{rules:?}"
        );
    }
    for rule in [
        "100:\tfrom all to 10.0.1.0/24 lookup main",
        "100:\tfrom all lookup main suppress_prefixlength 0",
    ] {
        let rules = [
            rule,
            "32765:\tfrom all lookup local",
            MAIN_RULE,
            DEFAULT_RULE,
        ];
        assert_eq!(captured_under(own, &rules, ""), Ok(listed(own)), "{rule}");
    }
    let to_own = [
        "100:\tfrom all to 10.0.1.0/24 lookup local",
        "200:\tfrom all prohibit",
        MAIN_RULE,
        DEFAULT_RULE,
    ];
    assert_eq!(captured_under(own, &to_own, ""), Ok(listed(own)));
    let alone = listing_of(&[
        inet("10.0.1.5", 24).broadcast("10.0.1.255"),
        inet("10.0.7.7", 32),
    ]);
    let through_alone = "10.0.4.0/24 via 10.0.7.7\n";
    let captured = captured_state(&[
        (ADDRESSES, &alone),
        (ROUTES, through_alone),
        (
            RULES,
            &format!("{LOCAL_RULE}\n{MAIN_RULE}\n{DEFAULT_RULE}\n"),
        ),
    ]);
    assert_eq!(
        captured.map(|state| state.routes),
        Ok(listed(through_alone))
    );
}

/// The kernel derives no `broadcast` entry for the last address of a prefix
/// whose network lies in 0.0.0.0/8, and none for a `broadcast` of
/// 255.255.255.255. Release assigns the address and replays main-table
/// routes alone, so a listed entry of either shape is one the returned
/// device would lack, and the capture must refuse it. The address's own
/// `local` entry is derived and dropped.
#[test]
fn the_capture_refuses_a_broadcast_entry_the_kernel_does_not_derive() {
    let wide = listing_of(&[inet("10.0.1.5", 4)]);
    let own = "local 10.0.1.5 table local proto kernel scope host src 10.0.1.5\n";
    assert_eq!(
        captured_routes(&wide, own),
        Ok(Vec::new()),
        "premise: the address's own entry is derived"
    );
    let listed =
        format!("{own}broadcast 15.255.255.255 table local proto kernel scope link src 10.0.1.5\n");
    assert_eq!(
        captured_routes(&wide, &listed),
        Err(EniError::Unverifiable("routes"))
    );
    let pair = listing_of(&[inet("10.0.3.0", 31).broadcast("255.255.255.255")]);
    let own = "local 10.0.3.0 table local proto kernel scope host src 10.0.3.0\n";
    assert_eq!(
        captured_routes(&pair, own),
        Ok(Vec::new()),
        "premise: the address's own entry is derived"
    );
    let listed = format!(
        "{own}broadcast 255.255.255.255 table local proto kernel scope link src 10.0.3.0\n"
    );
    assert_eq!(
        captured_routes(&pair, &listed),
        Err(EniError::Unverifiable("routes"))
    );
}

/// A network namespace with no IPv6 address can hold an IPv6 route all the
/// same. An ENI whose link is up and ready with IPv6 enabled and its
/// address generation off can hold the kernel's `multicast ff00::/8` in
/// the local table, and can take a route in the main table. The capture's
/// IPv6 program looks the
/// word `all` up on its own: where a names file gains a table of that
/// name behind the IPv4 program's load, the IPv6 listing holds that one
/// table, with no member `table` on any route, and leaves the ENI's
/// routes out. The bind would then remove a route no record holds. So
/// the capture reads the kernel's own listing of the routes of
/// every IPv6 table, which takes no table's name, and where no route of
/// the IPv6 listing stands in another table than main
/// and the namespace holds no
/// address, it refuses with
/// `tables` where that listing holds a route.
///
/// The three captures of that bind. The first, beside the ENI's multicast
/// entry, returns the record. The closing one beside a listing of every
/// table, which holds the route the ENI gained, `2001:db8:1::/64`, refuses
/// with `routes`, and so does the closing one beside an empty listing of
/// the one table named `all`: the kernel's own listing holds the route on
/// the ENI, which is none of the kernel's entries for it. The closing one
/// beside a listing of that table that holds another device's route with
/// no member `table` refuses with `tables`:
/// a capture that asked nothing of that listing would return the first
/// capture's record again, and the bind would go on.
///
/// The kernel lists, with a table's routes, the entry it keeps at the
/// table's root while the table holds no route to `::/0`, and a namespace
/// with nothing else in that listing holds
/// no IPv6 route: no route of another table than main is asked of its
/// IPv6 listing, as on a host that has
/// IPv6 disabled on every device. A line that differs from the root's
/// entry in its destination, its prefix length, its metric or its flags
/// is a route. A line that names no device is no line of the listing's
/// form of ten fields, and refuses with `routes`. A listing that cannot
/// be read refuses with `ipv6_route`, beside an empty IPv6 listing and
/// beside a route of another table than main alike. A route of another device alone, in the main
/// table, refuses beside a listing of every table: no route of it stands
/// in another table. The last of these rows is a namespace whose only
/// IPv6 address is tentative and holds no local-table entry:
/// it refuses with `tables` beside a listing of every table and a kernel
/// listing with no route, since a namespace that holds an address is
/// asked for the witness whatever the kernel lists. The rows behind it
/// carry comments of their own.
#[test]
fn a_capture_in_a_namespace_with_no_ipv6_address_asks_the_ipv6_witness_where_the_kernel_lists_an_ipv6_route()
 {
    const EMPTY: &str = "[]\n";
    const TENTATIVE: &str = "fe80000000000000081122fffe334466 02 40 20 c0     ens5\n";
    // The kernel's multicast entry of an interface that is up with IPv6 enabled, the route the ENI
    // gains in the main table, and another device's route there.
    let multicast6 = || Route::multicast("ens6");
    let gained6 = || Route::to("2001:db8:1::/64").dev("ens6");
    let named6 = || Route::to("2001:db8:9::/64").dev("ens5");
    // A listing of every table, and one of a single table, whose routes hold no member `table`.
    let every = |routes: &[Route]| fake_routes::json(routes);
    let one_table = |routes: &[Route]| {
        let listed = fake_routes::json(routes);
        let single = listed.replace(",\"table\":\"254\"", "");
        assert_ne!(
            single, listed,
            "premise: the routes of one table hold no `table`"
        );
        single
    };
    let zero = "0".repeat(32);
    // A line of the kernel's listing with no source and no gateway.
    let entry = |destination: &str, prefix: &str, metric: &str, flags: &str, device: &str| {
        format!(
            "{destination} {prefix} {zero} 00 {zero} {metric} 00000001 00000000 {flags} {device:>8}\n"
        )
    };
    // The entry at the root of the main table and of the local table, as Linux 6.12 lists them.
    let root = entry(&zero, "00", "ffffffff", "00200200", "lo");
    let roots = format!("{root}{root}");
    // The ENI's multicast entry at the metric the kernel gives it, 256.
    let multicast = entry(
        "ff000000000000000000000000000000",
        "08",
        "00000100",
        "00000001",
        "ens6",
    );
    let gained = v6_route_line("20010db8000100000000000000000000", "40", "ens6");
    let named = v6_route_line("20010db8000900000000000000000000", "40", "ens5");
    let captured = |addresses: &str, table: Option<&str>, listed: &str| {
        let fixture = Fixture::new(512);
        let kernel = FakeKernel::new(&fixture.host);
        fixture.file("proc/thread-self/net/if_inet6", addresses);
        match table {
            Some(table) => fixture.file("proc/thread-self/net/ipv6_route", table),
            None => fs::remove_file(fixture.root.join("proc/thread-self/net/ipv6_route")).unwrap(),
        }
        set(&kernel, READ6[1], Some(listed.to_owned()));
        let host: &Host = &fixture.host;
        host.net_state(&kernel, "ens6")
    };
    let routes = || Err(EniError::Unverifiable("routes"));
    let tables = || Err(EniError::Unverifiable("tables"));
    let unread = || Err(EniError::Unverifiable("ipv6_route"));
    let held = format!("{roots}{multicast}");
    let closing = format!("{roots}{multicast}{gained}");
    let record = captured("", Some(&held), &every(&[multicast6()]));
    assert!(
        record.is_ok(),
        "premise: the first capture, beside the ENI's multicast entry, returns the record: {record:?}"
    );
    assert_eq!(
        [
            captured("", Some(&closing), &every(&[gained6(), multicast6()])),
            captured("", Some(&closing), EMPTY),
            captured(
                "",
                Some(&format!("{closing}{named}")),
                &one_table(&[named6()])
            ),
        ],
        [routes(), routes(), tables()],
        "the closing capture behind the route the ENI gained: beside a listing of every table, beside \
         a listing of an empty table named `all`, where the kernel's own listing holds the route, and \
         beside a listing of such a table that holds \
         another device's route; the first capture returned {record:?}"
    );
    assert_eq!(
        [
            captured("", Some(&roots), EMPTY),
            captured("", Some(""), EMPTY),
            captured("", None, &every(&[multicast6()])),
        ],
        [record.clone(), record.clone(), unread()],
        "a kernel listing of the tables' root entries alone and an \
         empty one, each beside an empty listing, return the record; a kernel listing that cannot be \
         read refuses beside a route of the local table"
    );
    let shaped = [
        entry(&"0".repeat(31), "00", "ffffffff", "00200200", "lo"),
        entry(
            "20010db8000100000000000000000000",
            "00",
            "ffffffff",
            "00200200",
            "lo",
        ),
        entry(&zero, "40", "ffffffff", "00200200", "lo"),
        entry(&zero, "00", "00000400", "00200200", "lo"),
        entry(&zero, "00", "ffffffff", "00200201", "lo"),
    ];
    for line in &shaped {
        assert_eq!(
            captured("", Some(&format!("{roots}{line}")), EMPTY),
            tables(),
            "beside an empty listing, a kernel listing that holds {line:?} behind the root entries"
        );
    }
    // A line that names no device holds nine fields, and is no line of the listing's form. Neither is
    // a root's entry with a word behind its device, eleven fields, which a reader that took the first
    // ten words of a line would pass.
    let deviceless = entry(&zero, "00", "ffffffff", "00200200", "");
    let surplus = entry(&zero, "00", "ffffffff", "00200200", "lo x");
    for line in [&deviceless, &surplus] {
        assert_eq!(
            captured("", Some(&format!("{roots}{line}")), EMPTY),
            routes(),
            "beside an empty listing, a kernel listing that holds {line:?} behind the root entries"
        );
    }
    assert_eq!(
        [
            captured("", None, EMPTY),
            captured("", Some(&format!("{roots}{named}")), &every(&[named6()])),
            captured(TENTATIVE, Some(&roots), EMPTY),
        ],
        [unread(), tables(), tables()],
        "a kernel listing that cannot be read beside an empty listing; another device's main-table \
         route alone in a listing of every table; a namespace whose only IPv6 address is \
         tentative beside an empty listing and a kernel listing with no route"
    );
    // The kernel separates the fields of its listing with ASCII spaces and prints a device's name as it
    // stands, and a name can hold a space outside ASCII. A root's entry on a loopback device of such a
    // name is ten fields all the same, and the capture returns the record as beside the roots above.
    let spaced = entry(&zero, "00", "ffffffff", "00200200", "lo\u{2003}x");
    assert_eq!(
        captured("", Some(&spaced.repeat(2)), EMPTY),
        record,
        "beside an empty listing, root entries alone whose device name holds U+2003: {spaced:?}"
    );
    // The seventh field of a line is the entry's reference count as the kernel reads it when it lists the
    // entry, a counter and no part of the entry's shape. The capture does not read it: root entries at
    // another count return the record as the roots above do.
    let counted =
        format!("{zero} 00 {zero} 00 {zero} ffffffff 00000003 00000000 00200200       lo\n");
    assert_eq!(
        captured("", Some(&counted.repeat(2)), EMPTY),
        record,
        "beside an empty listing, root entries alone at another reference count: {counted:?}"
    );
    // A root's entry holds no source. A line that differs from one in its source alone, or in the prefix
    // length of its source alone, is a route: the kernel lists so a reject route to `::/0` from a source
    // prefix at the metric `ffffffff`, which a caller wrote.
    let from = |source: &str, length: &str| {
        format!("{zero} 00 {source} {length} {zero} ffffffff 00000001 00000000 00200200       lo\n")
    };
    for line in [
        from("20010db8000200000000000000000000", "00"),
        from(&zero, "40"),
    ] {
        assert_eq!(
            captured("", Some(&format!("{roots}{line}")), EMPTY),
            tables(),
            "beside an empty listing, a kernel listing that holds {line:?} behind the root entries"
        );
    }
    // The capture holds the destination of a root's entry to zero by itself, and not through the source,
    // which it holds to the destination: a line whose destination and source read one address other than
    // zero, each at the prefix length zero, is a route.
    let paired = "20010db8000200000000000000000000";
    let paired =
        format!("{paired} 00 {paired} 00 {zero} ffffffff 00000001 00000000 00200200       lo\n");
    assert_eq!(
        captured("", Some(&format!("{roots}{paired}")), EMPTY),
        tables(),
        "beside an empty listing, a kernel listing that holds {paired:?} behind the root entries"
    );
    // The kernel's own `multicast ff00::/8` of a device that is up, at the metric the kernel gives it, is
    // a route of the kernel's listing and no root's entry. Another device's, alone behind the root
    // entries and beside a listing that holds no route, refuses with `tables`. The ENI's own is there a
    // line beyond the routes the listing of `ip` holds, which may be a route of another table in the
    // entry's shape, and refuses with `routes`.
    let multicast_alone = |device: &str| {
        entry(
            "ff000000000000000000000000000000",
            "08",
            "00000100",
            "00000001",
            device,
        )
    };
    assert_eq!(
        ["ens5", "ens6"].map(|device| {
            let table = format!("{roots}{}", multicast_alone(device));
            captured("", Some(&table), EMPTY)
        }),
        [tables(), routes()],
        "beside an empty listing, a kernel listing that holds the kernel's multicast entry alone \
         behind the root entries: (another device's, the ENI's)"
    );
    // The judgment of the tables stands behind every refusal of what the listing holds. A main-table
    // route of the ENI that is none of the kernel's entries refuses with `routes`, beside a kernel
    // listing that holds it and a listing in which no route stands in another table than main: the
    // same listing without that route refuses with `tables` above.
    assert_eq!(
        captured("", Some(&closing), &every(&[gained6()])),
        routes(),
        "a main-table route of the ENI, beside a kernel listing that holds it and a listing in which \
         no route stands in another table than main"
    );
}

/// On a host with IPv6 a capture holds the ENI's IPv6 routes against the
/// kernel's own listing of its route tables, beside the listing of `ip`.
/// The kernel's dump can leave a route out of every run of `ip` on a host
/// that nothing changes: it gives the next hops of a multipath route as
/// one record and goes on behind the last of them, past a route of the
/// same prefix and metric that stands between two of them, and a
/// multipath record that fits no reply can end the dump as complete. The
/// kernel's own listing prints each route as a line of its own, so a line
/// of it on the ENI that is none of the kernel's own entries for the ENI
/// refuses the capture with `routes`.
///
/// The first capture, beside the ENI's three kernel entries in both
/// listings, returns the record. In the first row the listing of `ip`
/// holds those entries and the loopback's, and the kernel's listing also
/// holds `2001:db8:1::/64` on the ENI. In the second the listing of `ip`
/// ends behind a multipath route of two other devices, as a dump that
/// ended there prints it, and the kernel's listing holds the route behind
/// that record, on the ENI. A capture that judged the ENI's routes from
/// the listing of `ip` alone would return the record in both.
///
/// The controls return the record: the same line on another device, and
/// the ENI's kernel entries alone at other reference counts. The kernel's
/// listing prints no table, so a line in the shape of a kernel entry can
/// be a route of another table, which the listing of `ip` left out and
/// which the kernel does not make again. A second line of the link-local
/// prefix's tuple on the ENI, beside one such route in the listing of
/// `ip`, refuses with `routes`, and so does the multicast entry beside a
/// listing of `ip` that lacks it; an entry that the listing of `ip` holds
/// and the kernel's listing lacks returns the record. A capture that
/// admitted a line by its shape alone would return it in all three. The
/// entries are counted apart: two lines of the prefix's tuple beside one
/// such route refuse also where the kernel's listing lacks the multicast
/// entry's line, so that it holds as many lines on the ENI as the listing
/// of `ip` holds routes of it. A capture that kept one count for the
/// three entries would return the record there. A line on the
/// ENI in the shape of one of its kernel entries but for one field is no
/// such entry and refuses: the link-local prefix at another metric, the
/// local entry of another address, the multicast entry through a next
/// hop, and the local entry under the flags of a plain route. A listing
/// that cannot be read refuses with `ipv6_route` beside a listing of `ip`
/// that holds a route of the local table, which a capture that read the
/// kernel's listing only for want of such a route would not open.
#[test]
fn a_capture_holds_the_eni_s_ipv6_routes_against_the_kernel_s_own_listing() {
    const LINK_LOCAL: &str = "fe80000000000000081122fffe334455 03 40 20 80     ens6\n";
    const ADDRESS: &str = "fe80::811:22ff:fe33:4455";
    const TABLE: &str = "proc/thread-self/net/ipv6_route";
    let zero = "0".repeat(32);
    // A line of the kernel's listing with no source: its destination, prefix length, next hop,
    // metric, reference count, flags and device.
    let line =
        |to: &str, length: &str, hop: &str, metric: &str, held: u32, flags: &str, on: &str| {
            format!("{to} {length} {zero} 00 {hop} {metric} {held:08x} 00000000 {flags} {on:>8}\n")
        };
    let (prefix, own, multicast) = (
        "fe800000000000000000000000000000",
        "fe80000000000000081122fffe334455",
        "ff000000000000000000000000000000",
    );
    // The ENI's three entries and the loopback's, as Linux 6.12 lists them for a device that
    // holds one link-local address, at the reference counts `held`, ahead of the two root entries.
    let entries = |held: u32| {
        [
            line(prefix, "40", &zero, "00000100", held, "00000001", "ens6"),
            line(
                &format!("{}1", "0".repeat(31)),
                "80",
                &zero,
                "00000000",
                held,
                "80200001",
                "lo",
            ),
            line(own, "80", &zero, "00000000", held, "80200001", "ens6"),
            line(multicast, "08", &zero, "00000100", held, "00000001", "ens6"),
            ROOT6.repeat(2),
        ]
        .concat()
    };
    let direct = |on: &str| {
        line(
            "20010db8000100000000000000000000",
            "40",
            &zero,
            "00000400",
            1,
            "00000001",
            on,
        )
    };
    let listed = || {
        vec![
            Route::link_local("ens6"),
            Route::local("::1", "lo"),
            Route::local(ADDRESS, "ens6"),
            Route::multicast("ens6"),
        ]
    };
    let captured = |table: Option<&str>, listed: Vec<Route>| {
        let fixture = Fixture::new(512);
        let kernel = FakeKernel::new(&fixture.host);
        fixture.file("proc/thread-self/net/if_inet6", LINK_LOCAL);
        match table {
            Some(table) => fixture.file(TABLE, table),
            None => fs::remove_file(fixture.root.join(TABLE)).unwrap(),
        }
        kernel.routes6.replace(listed);
        fixture.host.net_state(&kernel, "ens6")
    };
    let routes = || Err(EniError::Unverifiable("routes"));
    let record = captured(Some(&entries(1)), listed());
    assert!(
        record.is_ok(),
        "premise: beside its kernel entries in both listings the ENI is captured: {record:?}"
    );
    let short = vec![
        Route::local("::1", "lo"),
        Route::to("2001:db8:9::/64")
            .hop(Hop::on("ens5").via("fe80::1"))
            .hop(Hop::on("ens7").via("fe80::2")),
    ];
    assert_eq!(
        [
            captured(Some(&format!("{}{}", direct("ens6"), entries(1))), listed()),
            captured(Some(&format!("{}{}", direct("ens6"), entries(1))), short),
        ],
        [routes(), routes()],
        "a route of the ENI that the kernel's listing alone holds: beside a listing of `ip` that holds \
         the ENI's kernel entries, and beside one that ends behind a multipath route of other devices"
    );
    assert_eq!(
        [
            captured(Some(&format!("{}{}", direct("ens5"), entries(1))), listed()),
            captured(Some(&entries(7)), listed()),
        ],
        [record.clone(), record.clone()],
        "the controls: the same line on another device, and the ENI's kernel entries alone at other \
         reference counts"
    );
    // The kernel's listing prints no table. A line in the shape of a kernel entry can so be a route of
    // another table, which the kernel does not make again: the listing may hold no more lines on the
    // ENI in an entry's shape than the listing of `ip` holds routes of that entry.
    let second = line(prefix, "40", &zero, "00000100", 1, "00000001", "ens6");
    let own_multicast = line(multicast, "08", &zero, "00000100", 1, "00000001", "ens6");
    let unlisted = || {
        let mut listed = listed();
        listed.pop();
        listed
    };
    assert_eq!(
        [
            captured(Some(&format!("{second}{}", entries(1))), listed()),
            captured(Some(&entries(1)), unlisted()),
        ],
        [routes(), routes()],
        "a line beyond the routes the listing of `ip` holds: a second line in the shape of the \
         link-local prefix's entry, and the multicast entry beside a listing of `ip` that lacks it"
    );
    assert_eq!(
        captured(Some(&entries(1).replace(&own_multicast, "")), listed()),
        record,
        "the control: an entry that the listing of `ip` holds and the kernel's listing lacks"
    );
    // Each entry has a count of its own. The kernel's listing here holds three lines on the ENI, as
    // the listing of `ip` holds three routes of it: two lines of the link-local prefix's tuple and the
    // local entry, beside one route of the prefix, the local entry and the multicast entry.
    let uneven = format!("{second}{}", entries(1).replace(&own_multicast, ""));
    assert_eq!(
        captured(Some(&uneven), listed()),
        routes(),
        "a second line of one entry beside a route of another entry whose line the kernel's listing \
         lacks, at equal totals"
    );
    let other = "fe80000000000000081122fffe334466";
    let shaped = [
        line(prefix, "40", &zero, "00000400", 1, "00000001", "ens6"),
        line(other, "80", &zero, "00000000", 1, "80200001", "ens6"),
        line(multicast, "08", own, "00000100", 1, "00000001", "ens6"),
        line(own, "80", &zero, "00000000", 1, "00000001", "ens6"),
    ];
    for line in &shaped {
        assert_eq!(
            captured(Some(&format!("{line}{}", ROOT6.repeat(2))), listed()),
            routes(),
            "a line on the ENI that is none of its kernel entries: {line:?}"
        );
    }
    assert_eq!(
        captured(None, listed()),
        Err(EniError::Unverifiable("ipv6_route")),
        "a kernel listing that cannot be read, beside a listing of `ip` that holds routes of the \
         local table"
    );
}

/// Two listings of the kernel's route table agree where their lines are
/// equal but for a line's seventh field, the route's reference count,
/// which use of the route moves with no change of the table. Here a
/// namespace with no IPv6 address lists the root entries of its two tables
/// beside an empty listing of `ip`, and the count of the first entry
/// stands one higher in each of six listings, under a still census: the
/// capture settles on the second listing, returns the record and leaves
/// four listings untaken. A compare of whole texts would find no two of
/// the six alike and refuse with `ipv6_route`. In the control the metric
/// of that entry moves in its place: no two listings agree, and the
/// capture refuses with `ipv6_route` behind all six.
#[test]
fn two_listings_of_the_kernel_s_routes_that_differ_in_a_reference_count_alone_agree() {
    const TABLE: &str = "proc/thread-self/net/ipv6_route";
    let zero = "0".repeat(32);
    let root = |metric: u32, held: u32| {
        format!("{zero} 00 {zero} 00 {zero} {metric:08x} {held:08x} 00000000 00200200       lo\n")
    };
    let captured = |listings: &[String]| {
        let fixture = Fixture::new(512);
        let kernel = FakeKernel::new(&fixture.host);
        fixture.file("proc/thread-self/net/if_inet6", "");
        kernel.routes6.replace(vec![]);
        let listings: Vec<&str> = listings.iter().map(String::as_str).collect();
        let script = table_reads(&fixture, TABLE, &listings);
        let state = fixture.host.net_state(&kernel, "ens6").map(drop);
        (state, script.left())
    };
    let counted: Vec<String> = (1..=6)
        .map(|held| format!("{}{}", root(u32::MAX, held), ROOT6))
        .collect();
    assert_eq!(
        captured(&counted),
        (Ok(()), 4),
        "a reference count alone moves: (the capture, the listings left untaken)"
    );
    let moved: Vec<String> = (1..=6)
        .map(|metric| format!("{}{}", root(metric, 1), ROOT6))
        .collect();
    assert_eq!(
        captured(&moved),
        (Err(EniError::Unverifiable("ipv6_route")), 0),
        "a metric moves: (the capture, the listings left untaken)"
    );
}

/// A listing of the kernel's route table outside its form, or past its
/// bound, is no listing to judge. A line that names no device holds nine
/// fields, and the resolution reads it neither as a default route of the
/// ENI nor as no such route: it refuses with `ipv6_route`, where a reader
/// that passed over the line would resolve the ENI. A listing is read to
/// the bound of a mount table. One byte past it refuses the capture with
/// `ipv6_route`; a listing of the bound's size is read whole and judged,
/// here as bytes that are no line of the form, which refuse with `routes`.
/// A read with no bound would take the larger listing whole and answer
/// `routes` for it as well.
#[test]
fn a_route_table_outside_its_form_or_past_its_bound_is_no_listing_to_judge() {
    const TABLE: &str = "proc/thread-self/net/ipv6_route";
    let fixture = Fixture::new(512);
    let metadata = FakeMetadata::new();
    fixture.file(TABLE, &ROOT6.repeat(2));
    let resolved = fixture.host.resolve_eni(&metadata, ENI);
    assert!(
        resolved.is_ok(),
        "premise: beside root entries alone the ENI resolves: {resolved:?}"
    );
    let zero = "0".repeat(32);
    let nameless = format!("{zero} 00 {zero} 00 {zero} 00000400 00000001 00000000 00000001\n");
    fixture.file(TABLE, &format!("{}{nameless}", ROOT6.repeat(2)));
    assert_eq!(
        fixture.host.resolve_eni(&metadata, ENI),
        Err(EniError::Unverifiable("ipv6_route")),
        "a default route that names no device, behind the root entries"
    );
    let captured = |bytes: u64| {
        let fixture = Fixture::new(512);
        let kernel = FakeKernel::new(&fixture.host);
        fixture.file("proc/thread-self/net/if_inet6", "");
        kernel.routes6.replace(vec![]);
        let table = fs::File::create(fixture.root.join(TABLE)).unwrap();
        table.set_len(bytes).unwrap();
        fixture.host.net_state(&kernel, "ens6").map(drop)
    };
    assert_eq!(
        [
            captured(super::host::MOUNT_TABLE_BYTES + 1),
            captured(super::host::MOUNT_TABLE_BYTES),
        ],
        [
            Err(EniError::Unverifiable("ipv6_route")),
            Err(EniError::Unverifiable("routes"))
        ],
        "(a listing one byte past the bound, a listing of the bound's size)"
    );
}

/// The capture judges the mounts over the kernel's route table ahead of
/// each listing's open. Here a mount comes to stand over `ipv6_route`
/// while the capture reads its first listing, behind that listing's
/// judgment and open: the second listing's judgment finds it, and the
/// capture refuses with `ipv6_route`. The file behind such a mount can
/// read as a table of root entries, here the same text, which a capture
/// that judged the mounts once for all its listings would take and return
/// the record. With the mount at another path the capture returns it.
#[test]
fn a_mount_over_the_kernel_s_routes_behind_the_first_listing_refuses_the_capture() {
    const MOUNTS: &str = "/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\n";
    /// Says that the capture is over, where it returned and where it unwound.
    struct Over<'a>(&'a std::sync::atomic::AtomicBool);
    impl Drop for Over<'_> {
        fn drop(&mut self) {
            self.0.store(true, std::sync::atomic::Ordering::Release);
        }
    }
    let roots = ROOT6.repeat(2);
    let captured = |over: &str| {
        let fixture = Fixture::new(512);
        let kernel = FakeKernel::new(&fixture.host);
        fixture.file("proc/thread-self/net/if_inet6", "");
        kernel.routes6.replace(vec![]);
        // The mount table with the mount, as the fixture writes it, held ready as a text.
        let mounts = fixture.root.join("proc/thread-self/mountinfo");
        fixture.mounts(&format!("{MOUNTS}tmpfs {over} tmpfs rw 0 0\n"));
        let covered = fs::read(&mounts).unwrap();
        fixture.mounts(MOUNTS);
        let table = fixture.root.join("proc/thread-self/net/ipv6_route");
        let staged = table.with_extension("next");
        fs::remove_file(&table).unwrap();
        let name = std::ffi::CString::new(table.as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: `name` is a NUL-terminated path that lives across the call.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        let over = std::sync::atomic::AtomicBool::new(false);
        let (ended, writer) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                use std::io::Write as _;
                use std::os::unix::fs::OpenOptionsExt as _;
                // The writer owns the one sender: where it ends with no send, as by a panic behind
                // its open, the sender ends with it and the case's receive returns at once.
                let ended = ended;
                // A writer's open of a FIFO that does not block succeeds once a reader's open stands,
                // and the capture's stands once it has judged the mounts and opens its first listing.
                // The writer tries for as long as the capture runs, so a capture that stands at that
                // open is met at the next try, however late it came there. The writer gives up, and
                // says so, only where a try fails that began with the capture over: no reader stood
                // at the FIFO then, and a capture that is over opens nothing more.
                let mut listing = loop {
                    let was_over = over.load(std::sync::atomic::Ordering::Acquire);
                    let opened = (fs::OpenOptions::new().write(true))
                        .custom_flags(libc::O_NONBLOCK)
                        .open(&table);
                    match opened {
                        Ok(listing) => break listing,
                        Err(_) if was_over => return ended.send(false).unwrap(),
                        Err(_) => std::thread::sleep(Duration::from_millis(1)),
                    }
                };
                // The second listing stands ready as a file of the same text, under the mount.
                fs::write(&staged, &roots).unwrap();
                fs::rename(&staged, &table).unwrap();
                fs::write(&mounts, &covered).unwrap();
                // The two lines fit the empty pipe whole, so the write does not wait on the reader.
                listing.write_all(roots.as_bytes()).unwrap();
                ended.send(true).unwrap();
            });
            let answer = {
                let _over = Over(&over);
                fixture.host.net_state(&kernel, "ens6").map(drop)
            };
            // The writer ends on each path: behind the capture's open, or once the capture is over.
            assert_eq!(
                writer.recv(),
                Ok(true),
                "premise: the capture opened its first listing while the writer waited for it"
            );
            answer
        })
    };
    assert_eq!(
        [
            captured("/proc/self/net/ipv6_route"),
            captured("/proc/self/net/arp"),
        ],
        [Err(EniError::Unverifiable("ipv6_route")), Ok(())],
        "(a mount over the kernel's listing behind its first reading, a mount at another path)"
    );
}

/// The capture takes the kernel's listing of the IPv6 routes as the kernel's
/// own, settled, behind the run of the four `ip` programs, on every
/// capture of a host with IPv6: it is the capture's second view of the
/// ENI's IPv6 routes. Each row is a namespace beside an IPv6 listing that
/// holds no route of the ENI but one of the kernel's own, whose kernel
/// lists the entries at its tables' roots. The first returns the record
/// beside three root entries, as a namespace with a third, empty table
/// lists them: the listing holds as many lines as one of two tables with a
/// route, so the line count tells the two apart in no row.
///
/// A mount the mount table lists over the listing leaves its text as it is
/// and refuses with `ipv6_route`: a mount's file can read as a table of root
/// entries. A listing that lacks a route, as the kernel lists the table
/// when another route leaves between two `read` calls, is not believed
/// alone: the next two listings show the route on the ENI, which is none
/// of the kernel's entries for it, and the capture refuses with `routes`. A
/// fourth listing, of root entries alone, stands behind those three, and
/// the case reads it itself behind the capture: a capture that took one
/// listing more would judge that one and return the record, or leave the
/// case the mark that stands past the last. Root entries alone under a
/// census that moves across every listing are not believed either: the
/// capture takes its six listings of the routes and refuses with
/// `ipv6_route`, and the case
/// reads the seventh itself, with the census that stood ready around it. Nor is a
/// listing across a deletion the census counts believed where it agrees
/// with an earlier one under a still census: behind root entries alone
/// under a still census and the same across a deletion, the next two
/// listings show the route, and the capture refuses with `routes`. Beside
/// a route of the IPv6 listing that stands in the local table, and in a
/// namespace that holds an address, the capture reads the kernel's listing
/// all the same: it takes the two listings that agree, which hold the
/// ENI's route, refuses with `routes`, and leaves the third, which the
/// case reads behind the capture. A capture that read the kernel's
/// listing only where the IPv6 listing holds no witness of its tables
/// would return the record in the first of those two rows. A
/// route the ENI gains while the capture's programs run refuses as well, in two
/// rows. In the first the scripted IPv6 program runs whole where the capture
/// feeds it, so the row tells the capture's read from one ahead of that
/// feed, which finds the root entries alone. In the second the fixture's
/// kernel runs each program at its finish, and the capture finishes the
/// IPv4 program first, the IPv6 program second, the program of the links
/// and the IPv4 rules third and the program of the address listing last.
/// The route appears while that last program runs, behind all four feeds
/// and behind the three other programs' ends: the row tells the capture's
/// read from one between the third program's finish and the address
/// listing's, and from every earlier one, each of
/// which finds the root entries alone. The row holds the fixture's switch itself as a
/// premise: a program that the fixture's kernel was fed under it has not
/// run, and runs at its finish.
#[test]
fn the_capture_reads_the_kernel_s_ipv6_routes_uncovered_settled_and_behind_its_ip_programs() {
    const MOUNTS: &str = "/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\n";
    const LISTING: &str = "proc/thread-self/net/ipv6_route";
    const TENTATIVE: &str = "fe80000000000000081122fffe334466 02 40 20 c0     ens5\n";
    let roots = ROOT6.repeat(2);
    // The kernel lists a table's routes ahead of the entry at its root: the main table's, then the
    // local table's.
    let closing = format!(
        "{}{roots}",
        v6_route_line("20010db8000100000000000000000000", "40", "ens6")
    );
    let namespace = || {
        let fixture = Fixture::new(512);
        let kernel = FakeKernel::new(&fixture.host);
        fixture.file("proc/thread-self/net/if_inet6", "");
        fixture.file(LISTING, &roots);
        kernel.routes6.replace(vec![]);
        (fixture, kernel)
    };
    let routes = Err(EniError::Unverifiable("routes"));
    let unread = Err(EniError::Unverifiable("ipv6_route"));
    let (fixture, kernel) = namespace();
    fixture.mounts(MOUNTS);
    fixture.file(LISTING, &ROOT6.repeat(3));
    let record = fixture.host.net_state(&kernel, "ens6");
    assert!(
        record.is_ok(),
        "premise: beside three root entries alone, under the mounts of the row below: {record:?}"
    );
    fixture.mounts(&format!(
        "{MOUNTS}tmpfs /proc/self/net/ipv6_route tmpfs rw 0 0\n"
    ));
    assert_eq!(
        fixture.host.net_state(&kernel, "ens6"),
        unread,
        "a mount over the kernel's listing"
    );
    let (fixture, kernel) = namespace();
    let listings = table_reads(&fixture, LISTING, &[&roots, &closing, &closing, &roots]);
    assert_eq!(
        fixture.host.net_state(&kernel, "ens6"),
        routes,
        "a listing that lost the ENI's route, then two that hold it"
    );
    assert_eq!(
        fs::read_to_string(fixture.root.join(LISTING)).unwrap(),
        roots,
        "the capture took those three listings and left the fourth, of root entries alone"
    );
    listings.all_taken();
    let (fixture, kernel) = namespace();
    // The address table settles in two listings under a still census, and the IPv6 program's one answer
    // stands under a still census of its own two reads. Each of the six listings of the
    // routes then stands across a deletion the census counts. A seventh listing stands ready behind them
    // under a still census of its own, so a capture that took it would read it whole.
    let listings = table_reads(&fixture, LISTING, &[roots.as_str(); 7]);
    let mut moved = vec![(0, 0), (0, 0), (0, 0)];
    moved.extend(EVERY_LISTING_MOVED);
    moved.push((6, 6));
    let moved = censuses(&moved);
    let census: Vec<&str> = moved.iter().map(String::as_str).collect();
    let stats = table_reads(&fixture, "proc/thread-self/net/rt6_stats", &census);
    assert_eq!(
        fixture.host.net_state(&kernel, "ens6"),
        unread,
        "root entries alone in every listing, each across a deletion the census counts"
    );
    let census =
        || fs::read_to_string(fixture.root.join("proc/thread-self/net/rt6_stats")).unwrap();
    assert_eq!(
        [census(), census()],
        [rt6_stats(2, 6), rt6_stats(2, 6)],
        "the capture took the census around six listings and left that of a seventh"
    );
    assert_eq!(
        fs::read_to_string(fixture.root.join(LISTING)).unwrap(),
        roots,
        "the capture took six listings and left the seventh"
    );
    listings.all_taken();
    stats.all_taken();
    let (fixture, kernel) = namespace();
    // The address table settles in two listings under a still census, and the IPv6 program's one answer
    // stands under a still census of its own two reads. The first listing of the routes
    // stands under a still census, the second across a deletion the census counts, and the third and
    // the fourth under a still census again.
    let listings = table_reads(&fixture, LISTING, &[&roots, &roots, &closing, &closing]);
    let agreed = censuses(&[(0, 0), (0, 0), (0, 0), (0, 0), (0, 1), (1, 1), (1, 1)]);
    let census: Vec<&str> = agreed.iter().map(String::as_str).collect();
    let stats = table_reads(&fixture, "proc/thread-self/net/rt6_stats", &census);
    assert_eq!(
        fixture.host.net_state(&kernel, "ens6"),
        routes,
        "root entries alone under a still census, the same across a deletion the census counts, \
         then two listings that hold the ENI's route"
    );
    listings.all_taken();
    stats.all_taken();
    // The kernel's listing is the capture's second view of the ENI's routes whatever the IPv6 listing
    // holds: beside a route of another table than main, and in a namespace that holds an address, the
    // capture takes two listings that agree, which hold the ENI's route, and leaves the third.
    for (addresses, listed, row) in [
        (
            "",
            vec![Route::multicast("ens6")],
            "beside the ENI's multicast entry, which stands in the local table",
        ),
        (
            TENTATIVE,
            vec![],
            "in a namespace whose only IPv6 address is tentative, beside an empty listing",
        ),
    ] {
        let (fixture, kernel) = namespace();
        fixture.file("proc/thread-self/net/if_inet6", addresses);
        kernel.routes6.replace(listed);
        let listings = table_reads(&fixture, LISTING, &[&closing, &closing, &roots]);
        assert_eq!(fixture.host.net_state(&kernel, "ens6"), routes, "{row}");
        assert_eq!(
            fs::read_to_string(fixture.root.join(LISTING)).unwrap(),
            roots,
            "{row}, the capture took two listings of the kernel's and left the third"
        );
        listings.all_taken();
    }
    let (fixture, kernel) = namespace();
    let (listing, gained) = (fixture.root.join(LISTING), closing.clone());
    let gain = Box::new(move || fs::write(listing, gained).unwrap());
    kernel.during_run.replace(Some((READ6[1].into(), gain)));
    assert_eq!(
        fixture.host.net_state(&kernel, "ens6"),
        routes,
        "a route the ENI gains while the IPv6 program runs"
    );
    assert!(
        kernel.during_run.borrow().is_none(),
        "premise: the IPv6 program listed every table's routes"
    );
    let (fixture, kernel) = namespace();
    kernel.at_finish.set(true);
    let program = ["-6", "-json", "-details", "-N", "-batch", "-"];
    let fed = (kernel.start("ip", &program).unwrap()).feed("rule show\n");
    assert!(
        kernel.runs.borrow().is_empty(),
        "premise: under the switch, a program the fixture's kernel was fed has not run"
    );
    fed.finish().unwrap();
    assert_eq!(
        *kernel.runs.borrow(),
        [READ6[2]],
        "premise: under the switch, a fed program runs at its finish"
    );
    let listing = fixture.root.join(LISTING);
    let gain = Box::new(move || fs::write(listing, closing).unwrap());
    kernel
        .during_run
        .replace(Some((fake_links::address_listing("ens6"), gain)));
    assert_eq!(
        fixture.host.net_state(&kernel, "ens6"),
        routes,
        "a route the ENI gains while the address listing's program finishes, behind the four programs' feeds \
         and the three other programs' ends"
    );
    assert!(
        kernel.during_run.borrow().is_none(),
        "premise: the address listing's program listed the ENI's addresses at its finish"
    );
}
