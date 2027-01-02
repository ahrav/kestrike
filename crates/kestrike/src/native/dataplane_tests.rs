//! The dataplane's inventory-derived inputs and its startup report.

use std::io;
use std::net::Ipv4Addr;
use std::num::NonZeroU32;
use std::os::unix::fs::MetadataExt;

use super::PATCHES;
use super::burst::Unproven;
use super::dataplane::{
    DataplaneError, POOLS, SOURCE_PORTS, StartupReport, Stop, Unstopped, allowed_devices, claim,
    current_eni, marked_eni, owner_pools, owners_devices, stations, stop_allowed, stop_functions,
};
use super::dma::{DmaMode, DmaReport, IovaMode};
use super::ena::{Llq, PortError, PortReading, PortReport};
use super::ena_reset::tests::Card;
use super::env::PciAddress;
use super::pci::Command;
use super::pci_tests::{BDF, Dir, Scratch, command_at, function_files, set_pending};
use crate::bind::{
    DeviceKind, Eni, EniBinding, HeldDirectory, Host, Mappings, NetState, NvmeBinding, VFIO,
    WcManifest, WcModule,
};
use crate::net::envelope::{HostBudget, OwnerDemand, Supported, check};

/// The boot ID of the fixtures' host and of the inventory [`mappings`] makes, in the kernel's form of one, so a start over them lays a mark of the boot that a later boot can tell stale.
pub(super) const BOOT: &str = "3d9a51c4-7e02-4b68-9f1d-c05e8a2b6f47";

/// The well-formed ID of another boot than [`BOOT`].
pub(super) const OTHER_BOOT: &str = "9c1f0e2d-3b4a-4c5d-8e6f-7a8b9c0d1e2f";

pub(super) fn mappings(volume: bool) -> Mappings {
    Mappings {
        instance: "i-0123456789abcdef0".into(),
        boot: BOOT.into(),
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
        marks: crate::bind::Marks::default(),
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

/// The stop of a start that attached no port tries every function and is proven only where every clear reads back with no request left pending. Behind a function whose command register reads all zeroes, so that its clear is refused, and behind one that did not open, the last function's bus mastering is cleared, and the stop is unproven: a stop that ended at its first refusal would leave that function enabled. A refusal behind a clear leaves the stop unproven too, so no one function's outcome stands for the others'. Over two functions that both clear, the stop is proven and both read clear. Behind a function whose clear reads back and whose Transactions Pending stays set, the stop is unproven and the function behind it is cleared all the same.
#[test]
fn the_stop_of_the_allowed_functions_tries_each_and_is_proven_only_where_every_clear_reads_back() {
    let (dead, behind) = (Dir::new(0, None), Dir::new(LIVE, Some(false)));
    // Each function of this case is one the start is shown to control, so each is cleared. A wait's pauses run on this thread and take no time.
    let held = |dir: &Dir| {
        Command::file_backed(&dir.0).map(|command| {
            command.pause_with(|| {});
            (command, Stop::Reset(Card::default()))
        })
    };
    let stop = |opened: Vec<io::Result<(Command, Stop<Card>)>>| {
        let functions = opened.into_iter().map(|opened| (BDF, opened));
        stop_functions(functions).map_err(|_| Unproven)
    };
    let unopened = Err(io::ErrorKind::NotFound.into());
    let tried = vec![held(&dead), unopened, held(&behind)];
    assert_eq!(stop(tried), Err(Unproven));
    assert_eq!(
        behind.command(),
        QUIET,
        "the function behind two refusals is stopped"
    );
    let (ahead, refusing) = (Dir::new(LIVE, Some(false)), Dir::new(0, None));
    let tried = [&ahead, &refusing].map(held);
    assert_eq!(
        stop(tried.into()),
        Err(Unproven),
        "a refusal behind a clear"
    );
    let both = [Dir::new(LIVE, Some(false)), Dir::new(LIVE, Some(false))];
    let opened = both.each_ref().map(held);
    assert_eq!(stop(opened.into()), Ok(()));
    let commands = both.each_ref().map(Dir::command);
    assert_eq!(commands, [QUIET; 2]);
    let waiting = [Dir::new(LIVE, Some(false)), Dir::new(LIVE, Some(false))];
    set_pending(&waiting[0].0, true);
    let opened = waiting.each_ref().map(held);
    assert_eq!(
        stop(opened.into()),
        Err(Unproven),
        "a request that stays pending"
    );
    let commands = waiting.each_ref().map(Dir::command);
    assert_eq!(
        commands, [QUIET; 2],
        "the function behind one that stays pending is stopped"
    );
}

/// The judged open of the command register, for the rows that show its refusal of a scratch host's ordinary files. It hands that refusal on. Where the open succeeds it drops the handle and fails the case, so the stop writes through nothing the judged open gave.
fn judged(host: &Host, bdf: &str) -> io::Result<Command> {
    let opened = Command::open(host, bdf).map(drop);
    Err(opened.expect_err("the judged open refuses a scratch host's ordinary file"))
}

/// Sets the command register of the scratch host's function at `bdf` as a probe leaves it, with bus mastering on.
fn enable(host: &Host, bdf: &str) {
    function_files(&host.pci(bdf), LIVE, Some(false));
}

/// The opener of a row whose function the stop does not open: it fails the case where the stop calls it.
fn unopened(_: &Host, bdf: &str) -> io::Result<Command> {
    panic!("the stop opened the function at {bdf}")
}

/// Writes the scratch host's mount table with one mount more, at the attribute `entry` of its function at `bdf`. A case calls it behind [`bound`], which writes the plain table.
fn cover(host: &Host, bdf: &str, entry: &str) {
    let line = format!("tmpfs /sys/bus/pci/devices/{bdf}/{entry} tmpfs rw 0 0\n");
    mounted(host, &format!("{TABLE}{line}"));
}

/// The reading of a port of the ENA driver with the MAC `mac`, at whatever address it is asked for.
fn ena_port(mac: [u8; 6]) -> PortReading {
    PortReading::Port(c"net_ena".to_owned(), mac)
}

fn stop_of(
    host: &Host,
    mappings: &Mappings,
    port: impl Fn(&str) -> PortReading,
    open: impl Fn(&Host, &str) -> io::Result<Command>,
    probed: bool,
) -> Result<(), Unproven> {
    let card = |_: &str| Ok(Card::default());
    stop_allowed(host, mappings, port, open, card, |_| probed).map_err(|_| Unproven)
}

/// The MAC the fixture's inventory records for its ENI.
const RECORDED_MAC: [u8; 6] = [0x0a, 0x11, 0x22, 0x33, 0x44, 0x55];

/// The stop writes a recorded function only where the start is shown to control it, and reads it where not.
///
/// The network function, on `vfio-pci`, by the reading of the port at its recorded address, which the stop asks once and of that address alone:
///
/// - A port of the ENA driver, with the recorded MAC or with another: cleared, and the stop is proven.
/// - On no driver the rule is the same one: with a port of the ENA driver the function is cleared, and with no port it takes no write and the stop is unproven.
///
/// The volume's controller, beside the ENI on `vfio-pci`, on a UIO driver and on none, with its bus mastering on: the stop opens it on no driver, writes nothing to it, and is proven by the ENI alone. That bit is on behind a controller's own disable as well, and off on a controller that still writes, so it says nothing of a controller.
///
/// The case rejects a stop that clears a function by its driver link alone, which writes a function another holder drives; one that takes a port for the controller's, or a controller's bus mastering for its stop; one that asks the recorded MAC of the port, which leaves enabled the function of a start whose port's attach refused for its MAC; one that takes any port's name for the ENA driver's; one that counts a function with no control shown as stopped whatever its register reads; one that ends at the first function with no control shown; and one that clears a function on no driver whatever shows of the start's control.
#[test]
fn the_stop_of_the_allowed_functions_writes_one_only_where_the_start_is_shown_to_control_it() {
    let recorded = mappings(false);
    let other = PortReading::Port(c"net_other".to_owned(), RECORDED_MAC);
    let rows = [
        (ena_port(RECORDED_MAC), true, LIVE, Ok(()), QUIET),
        (ena_port([0x0a, 0, 0, 0, 0, 1]), true, LIVE, Ok(()), QUIET),
        (PortReading::Absent, false, LIVE, Err(Unproven), LIVE),
        (PortReading::Failed, true, LIVE, Err(Unproven), LIVE),
        (other.clone(), true, LIVE, Err(Unproven), LIVE),
        (PortReading::Absent, false, QUIET, Ok(()), QUIET),
        (PortReading::Absent, true, QUIET, Err(Unproven), QUIET),
        (PortReading::Failed, false, QUIET, Err(Unproven), QUIET),
        (other, false, QUIET, Err(Unproven), QUIET),
        (PortReading::Absent, false, 0, Err(Unproven), 0),
    ];
    for (row, (reading, probed, starts, stopped, ends)) in rows.into_iter().enumerate() {
        let scratch = Scratch::new("");
        let host = scratch.host();
        function_files(&host.pci(BDF), starts, Some(true));
        bound(host, BDF, VFIO);
        let asked = std::cell::Cell::new(0);
        let port = |bdf: &str| {
            assert_eq!(bdf, BDF, "row {row}: the port is read at the ENI's address");
            asked.set(asked.get() + 1);
            reading.clone()
        };
        let seen = (
            stop_of(host, &recorded, port, file_backed, probed),
            command_at(&host.pci(BDF)),
        );
        assert_eq!(seen, (stopped, Some(ends)), "row {row}: {reading:?}");
        assert_eq!(asked.get(), 1, "row {row}: the port is read once");
    }

    // On no driver the rule of control is the same one: a function the start is not shown to control takes no write.
    for (reading, stopped, ends) in [
        (ena_port(RECORDED_MAC), Ok(()), QUIET),
        (PortReading::Absent, Err(Unproven), LIVE),
    ] {
        let scratch = Scratch::new("");
        let host = scratch.host();
        function_files(&host.pci(BDF), LIVE, Some(true));
        let port = |_: &str| reading.clone();
        let seen = (
            stop_of(host, &recorded, port, file_backed, false),
            command_at(&host.pci(BDF)),
        );
        assert_eq!(seen, (stopped, Some(ends)), "on no driver: {reading:?}");
    }

    let owner = mappings(true);
    let controller = owner
        .nvme
        .as_ref()
        .expect("an owner's inventory")
        .bdf
        .clone();
    let unopened = |host: &Host, bdf: &str| {
        assert_eq!(bdf, BDF, "the stop opens no controller");
        file_backed(host, bdf)
    };
    for driver in [Some(VFIO), Some("uio_pci_generic"), None] {
        let scratch = Scratch::new("");
        let host = scratch.host();
        std::fs::create_dir_all(host.pci(&controller)).unwrap();
        function_files(&host.pci(&controller), LIVE, Some(false));
        if let Some(driver) = driver {
            bound(host, &controller, driver);
        }
        bound(host, BDF, VFIO);
        let port = |bdf: &str| {
            assert_eq!(bdf, BDF, "no port is read for the controller");
            ena_port(RECORDED_MAC)
        };
        let seen = (
            stop_of(host, &owner, port, unopened, false),
            command_at(&host.pci(&controller)),
            command_at(&host.pci(BDF)),
        );
        let left = (Ok(()), Some(LIVE), Some(QUIET));
        assert_eq!(seen, left, "the controller on {driver:?}");
    }
}

#[test]
fn a_probe_that_left_no_port_is_told_apart_from_a_port_that_did_not_read() {
    let recorded = mappings(false);
    let rows = [
        (PortReading::Absent, true, true),
        (PortReading::Failed, true, false),
        (PortReading::Absent, false, false),
    ];
    for (reading, probed, unported) in rows {
        let scratch = Scratch::new("");
        let host = scratch.host();
        function_files(&host.pci(BDF), LIVE, Some(true));
        bound(host, BDF, VFIO);
        let port = |_: &str| reading.clone();
        let card = |_: &str| Ok(Card::default());
        let stopped = stop_allowed(host, &recorded, port, file_backed, card, |_| probed);
        let told = matches!(stopped, Err(Unstopped::Unported(_)));
        assert_eq!(told, unported, "{reading:?} {probed}: {stopped:?}");
        assert!(stopped.is_err());
    }
}

/// A recorded function that the start's probe opened is not shown stopped by the driver it stands under at the stop, nor by its entry having left the bus. Each row is the scratch host's one function, which the fixture's inventory records as its ENI: on the kernel's own driver with its bus mastering on, as a probe leaves it, and on no driver with no entry at its address. Each reading runs twice: with the start's probe of the function shown, and, as its control, with none shown.
///
/// - The probe opened it: the stop is refused as unproven, in words that name the function and the probe. It reads no port and opens no register, so it writes nothing: the row's port and its opener fail the case where the stop calls them, and a register that stands reads as it did.
/// - The probe did not open it: the function counts as stopped, with no port read, no open and no write.
///
/// The case rejects a stop that takes another driver's link, or an entry gone from the bus, for the stop of a function its own probe opened, ahead of any look at that probe; one that refuses the two readings whatever the probe shows, which holds the release of a start whose function stood under its kernel driver all along; and one that opens or writes such a function, which would stop another holder's device.
#[test]
fn a_function_the_start_s_probe_opened_is_not_shown_stopped_by_another_driver_or_by_a_left_bus() {
    let recorded = mappings(false);
    // The driver link, the command register ahead of the stop, `None` where no entry stands, and whether the start's probe opened the function.
    let rows = [
        (Some("ena"), Some(LIVE), true),
        (None, None, true),
        (Some("ena"), Some(LIVE), false),
        (None, None, false),
    ];
    // Each row as the stop answered it: `None` for a function that counts as stopped, and for a refusal whether it is the unproven one and names the function and the probe. The rows are held together to one expectation, so a form that fails shows what it does with each reading.
    let mut seen = Vec::new();
    for (driver, starts, probed) in rows {
        let scratch = Scratch::new("");
        let host = scratch.host();
        match starts {
            None => std::fs::remove_dir_all(host.pci(BDF)).unwrap(),
            Some(command) => function_files(&host.pci(BDF), command, Some(true)),
        }
        if let Some(driver) = driver {
            bound(host, BDF, driver);
        }
        let unread = |bdf: &str| -> PortReading { panic!("the stop read a port at {bdf}") };
        let card = |_: &str| Ok(Card::default());
        let stopped = stop_allowed(host, &recorded, unread, unopened, card, |_| probed);
        let what = format!("on {driver:?}, probed {probed}");
        assert_eq!(command_at(&host.pci(BDF)), starts, "{what}: the register");
        let unshown = match &stopped {
            Ok(()) => None,
            Err(Unstopped::Unproven(why)) => Some(why.contains(BDF) && why.contains("probe")),
            Err(Unstopped::Unported(_)) => Some(false),
        };
        seen.push((driver, probed, unshown));
    }
    let expected = rows.map(|(driver, _, probed)| (driver, probed, probed.then_some(true)));
    assert_eq!(
        seen, expected,
        "a reading is refused as unproven, naming the function and the probe, only where the probe opened the function"
    );
}

/// The native stop clears a recorded function that stands on `vfio-pci` or on no driver and writes no other. Each row is the scratch host's one function, which the fixture's inventory records as its ENI, by its driver link, its command register ahead of the stop, whether the mount table reads, and its opener.
///
/// - On `vfio-pci`, and on no driver with its `config` standing: the stop opens it, and its bus mastering, enabled as a probe leaves it, reads clear.
/// - On the kernel's own driver: no write, and the stop is proven.
/// - On each of the two UIO drivers: no open and no write, and the stop is unproven. Those two rows' opener fails the case where the stop calls it.
/// - On no driver with no function at the address: nothing to write, and the stop is proven. On no driver with its entry standing and no `config`: the open fails, and the stop is unproven.
/// - Under a mount table that cannot be read, on `vfio-pci` and on the kernel's driver alike: no write, and the stop is unproven.
/// - On `vfio-pci` and on no driver alike, through the judged open, which refuses the scratch host's ordinary files: no write, and the stop is unproven. Those two rows' opener fails the case where the judged open succeeds.
/// - On no driver with a command register that reads all zeroes, which the clear refuses ahead of its write: the stop is unproven.
///
/// A function on `vfio-pci` that shows no `reset` entry, and one whose `reset` a mount covers, are each opened and cleared: the stop opens the command register alone and asks no judgment of `reset`.
///
/// Under a mount the table lists at the function's `driver` link, over a function on the kernel's driver, the link cannot be read; under one at its `config`, over a function that shows none and over one whose `config` stands, the function cannot be judged. The stop is unproven under each, and a register that stands reads as it did.
///
/// Over an owner's inventory, whose controller stands on the kernel's driver ahead of its ENI on `vfio-pci`, the controller takes no write and the ENI is cleared, also under a mount at the controller's driver link and with the controller on `vfio-pci` too. A record whose address parses to the ENI's and names the controller's directory, and one whose address parses to the ENI's and names no directory, are no canonical addresses: the stop reads no link through either, writes nothing and is unproven. An inventory that records no device has nothing to stop, is proven and writes no function, though one stands enabled on `vfio-pci`.
///
/// The case rejects a stop that clears nothing and reports the opens alone; one that goes by the recorded address alone, which writes a function on the kernel's driver; one that leaves a function with no driver enabled; one that counts a function with no driver that did not open, or whose `config` it cannot judge or does not find, as gone from the bus; one that counts a function on a UIO driver as stopped, or opens it; one that reads a link without the mount table's judgment or ahead of the judgment of its address, which passes over a function whose link reads as another's; and one whose walk ends at the first function it passes over.
#[test]
fn the_stop_of_the_allowed_functions_clears_one_on_vfio_pci_or_on_no_driver_and_writes_no_other() {
    /// The driver link; the command register ahead of the stop, `None` where no function stands; whether the mount table reads; the opener; then the stop's result and the command register behind it.
    type Row = (
        Option<&'static str>,
        Option<u16>,
        bool,
        fn(&Host, &str) -> io::Result<Command>,
        Result<(), Unproven>,
        Option<u16>,
    );
    let live = Some(LIVE);
    // The rows of this case turn on a function's driver link and paths: each runs with the start's own port at the ENI's address, so a function that is opened is cleared.
    let stop = |host: &Host, mappings: &Mappings, open: fn(&Host, &str) -> io::Result<Command>| {
        stop_of(host, mappings, |_| ena_port(RECORDED_MAC), open, false)
    };
    let rows: [Row; 11] = [
        (Some(VFIO), live, true, file_backed, Ok(()), Some(QUIET)),
        (None, live, true, file_backed, Ok(()), Some(QUIET)),
        (Some("ena"), live, true, file_backed, Ok(()), live),
        (Some("igb_uio"), live, true, unopened, Err(Unproven), live),
        (
            Some("uio_pci_generic"),
            live,
            true,
            unopened,
            Err(Unproven),
            live,
        ),
        (None, None, true, file_backed, Ok(()), None),
        (Some(VFIO), live, false, file_backed, Err(Unproven), live),
        (Some("ena"), live, false, file_backed, Err(Unproven), live),
        (Some(VFIO), live, true, judged, Err(Unproven), live),
        (None, live, true, judged, Err(Unproven), live),
        (None, Some(0), true, file_backed, Err(Unproven), Some(0)),
    ];
    let recorded = mappings(false);
    let register = |host: &Host, bdf: &str| command_at(&host.pci(bdf));
    for (row, (driver, starts, readable, open, stopped, ends)) in rows.into_iter().enumerate() {
        let scratch = Scratch::new("");
        let host = scratch.host();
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
        let seen = (stop(host, &recorded, open), register(host, BDF));
        assert_eq!(seen, (stopped, ends), "row {row}: on {driver:?}");
    }

    let scratch = Scratch::new("");
    let host = scratch.host();
    std::fs::remove_file(host.pci(BDF).join("config")).unwrap();
    let unopened = stop(host, &recorded, file_backed);
    assert_eq!(unopened, Err(Unproven), "an entry with no `config`");

    for covered in [false, true] {
        let scratch = Scratch::new("");
        let host = scratch.host();
        bound(host, BDF, VFIO);
        match covered {
            true => cover(host, BDF, "reset"),
            false => std::fs::remove_file(host.pci(BDF).join("reset")).unwrap(),
        }
        let seen = (stop(host, &recorded, file_backed), register(host, BDF));
        let reset = if covered { "a covered" } else { "no" };
        assert_eq!(
            seen,
            (Ok(()), Some(QUIET)),
            "a function with {reset} `reset`"
        );
    }

    for (attribute, driver, stands) in [
        ("driver", Some("ena"), true),
        ("config", None, false),
        ("config", None, true),
    ] {
        let scratch = Scratch::new("");
        let host = scratch.host();
        if let Some(driver) = driver {
            bound(host, BDF, driver);
        }
        if !stands {
            std::fs::remove_file(host.pci(BDF).join("config")).unwrap();
        }
        cover(host, BDF, attribute);
        let seen = (stop(host, &recorded, file_backed), register(host, BDF));
        let unwritten = (Err(Unproven), stands.then_some(LIVE));
        assert_eq!(seen, unwritten, "under a cover of `{attribute}`");
    }

    let owner = mappings(true);
    let controller = owner
        .nvme
        .as_ref()
        .expect("an owner's inventory")
        .bdf
        .clone();
    let scratch = Scratch::new("");
    let host = scratch.host();
    std::fs::create_dir_all(host.pci(&controller)).unwrap();
    enable(host, &controller);
    bound(host, &controller, "nvme");
    bound(host, BDF, VFIO);
    let both = |host: &Host| (register(host, &controller), register(host, BDF));
    let detour = format!("{BDF}/../{controller}");
    for address in [detour, BDF.replace('.', ":")] {
        let mut misnamed = mappings(false);
        misnamed.eni.as_mut().expect("an ENI").eni.bdf = address.clone();
        let seen = (stop(host, &misnamed, file_backed), register(host, BDF));
        assert_eq!(seen, (Err(Unproven), live), "the address {address:?}");
    }

    cover(host, &controller, "driver");
    let cleared = (Ok(()), (live, Some(QUIET)));
    let seen = (stop(host, &owner, file_backed), both(host));
    assert_eq!(seen, cleared, "a mount at the controller's driver link");
    mounted(host, TABLE);
    enable(host, BDF);

    let seen = (stop(host, &owner, file_backed), both(host));
    assert_eq!(seen, cleared);

    bound(host, &controller, VFIO);
    std::fs::write(host.pci(&controller).join("device"), "0x8061\n").unwrap();
    for inventory in [&recorded, &owner] {
        enable(host, BDF);
        let seen = (stop(host, inventory, file_backed), both(host));
        assert_eq!(seen, cleared, "both on `vfio-pci`");
    }

    let mut empty = mappings(false);
    empty.eni = None;
    enable(host, BDF);
    let seen = (stop(host, &empty, file_backed), both(host));
    assert_eq!(seen, (Ok(()), (live, live)), "an empty inventory");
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

/// The startup report names the DMA posture, the port's effective settings, the low-latency prefix, the checked module and, last, the native build pins: a start asks the card for no count.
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
            rx_wanted: 1024,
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
        &format!("native {}", spdk_sys::PINS),
    ] {
        assert!(text.contains(needle), "{needle} in {text}");
    }
    let last = text.lines().last();
    let pins = format!("native {}", spdk_sys::PINS);
    assert_eq!(last, Some(&*pins), "a start reads no count of the card");
    assert_eq!(report.short_ring(), None, "the ring is the one it wanted");
    let bounded = StartupReport {
        port: PortReport {
            rx_ring: 512,
            ..report.port
        },
        ..report.clone()
    };
    assert_eq!(
        bounded.short_ring().as_deref(),
        Some(
            "the network function 0000:00:06.0 grants a receive ring of 512 frames where the plan asks for 1024: \
             frames that arrive behind a full ring are lost, and their senders send them again"
        )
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

/// Two whole records under one mount ID, each at a place beside both ID files and attached to the root mount of [`MOUNTS`] and of the plain table. Behind either table every record parses, and the table's check, which lists each mount ID once, rejects the table.
pub(super) const SHARED_ID: &str =
    "23 20 0:23 / /mnt rw - tmpfs tmpfs rw\n23 20 0:24 / /srv rw - tmpfs tmpfs rw\n";

/// A scratch host whose instance and boot IDs are `i-0123456789abcdef0` and [`BOOT`], in a directory of the test user's own under the crate's checked scratch base.
pub(super) fn host() -> (Host, std::path::PathBuf) {
    let base = crate::bind::fixture::temp_base();
    let root = crate::scratch::own_dir(&base, "dataplane-host", 0o700);
    let boot = format!("{BOOT}\n");
    for (file, text) in [
        (
            "sys/devices/virtual/dmi/id/board_asset_tag",
            "i-0123456789abcdef0\n",
        ),
        ("proc/sys/kernel/random/boot_id", boot.as_str()),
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
    mounted(&host, TABLE);
    (host, root)
}

/// The mount table of a scratch host: a root, a `proc` and a whole `sysfs`, under which the bind module's readings take the host's files as the kernel's own.
const TABLE: &str =
    "/dev/nvme0n1p1 / xfs rw 0 0\nproc /proc proc rw 0 0\nsysfs /sys sysfs rw 0 0\n";

/// Writes `table` as the mount table that a thread of the scratch `host` reads.
fn mounted(host: &Host, table: &str) {
    std::fs::create_dir_all(host.proc.join("thread-self")).unwrap();
    let records = crate::bind::fixture::mountinfo(table, "/");
    std::fs::write(host.proc.join("thread-self/mountinfo"), records).unwrap();
}

/// A state of [`UNSHOWN`] by its name, with whether the state's table stands and each of its records parses, which is what a hosted start's check of its paths asks of the table ([`Host::proc_mounts`]) ahead of the host's check, and the step that takes a scratch host there from its plain table.
type Unshown = (&'static str, bool, fn(&Host));

/// Three states of a scratch host in which its two ID files read as [`host`] wrote them and the bind module's reading shows no instance and boot IDs: no mount table; the plain table ahead of a record that is cut ahead of its ` - ` separator, at a place beside both files, which the table's check rejects; and the plain table ahead of [`SHARED_ID`], whose records all parse and which the check rejects. The first state rejects a check that takes the files as they stand where the mount table cannot be read, the second one that takes them where a record does not parse, and the third one that takes them where every record parses and the table fails its check, as a reading of the table record by record does. A mount over an ID's file, under which a host shows no IDs as well, is a row of [`COVERS`].
pub(super) const UNSHOWN: [Unshown; 3] = [
    ("no mount table", false, |host| {
        std::fs::remove_file(host.proc.join("thread-self/mountinfo")).unwrap();
    }),
    ("a mount table with a record cut short", false, |host| {
        let records = crate::bind::fixture::mountinfo(TABLE, "/");
        let table = host.proc.join("thread-self/mountinfo");
        std::fs::write(table, format!("{records}23 20 0:23 / /mnt rw\n")).unwrap();
    }),
    ("a mount table with one ID in two records", true, |host| {
        let records = crate::bind::fixture::mountinfo(TABLE, "/");
        let table = host.proc.join("thread-self/mountinfo");
        std::fs::write(table, format!("{records}{SHARED_ID}")).unwrap();
    }),
];

/// Shows the function at `bdf` of the scratch `host` as an ENA device by its PCI id, bound to `driver`, under a mount table that lists a root, a `proc` and a whole `sysfs`: what the bind module's reading of a function's driver link and of its PCI id needs of a host.
pub(super) fn bound(host: &Host, bdf: &str, driver: &str) {
    let function = host.pci(bdf);
    std::fs::create_dir_all(&function).unwrap();
    let link = function.join("driver");
    let _ = std::fs::remove_file(&link);
    let serving = host.sys.join("bus/pci/drivers").join(driver);
    std::fs::create_dir_all(&serving).unwrap();
    std::os::unix::fs::symlink(serving, link).unwrap();
    // Amazon's vendor ID and the ENA's device ID, as the function's sysfs directory shows them.
    std::fs::write(function.join("vendor"), "0x1d0f\n").unwrap();
    std::fs::write(function.join("device"), "0xec20\n").unwrap();
    mounted(host, TABLE);
}

/// The address of the inventory's network function, and a second address beside it that no inventory records.
const RECORDED: &str = "0000:00:06.0";
const DECOY: &str = "0000:00:07.0";

/// The command register of a function as a probe leaves it, with bus mastering on, and with bus mastering off.
const LIVE: u16 = 0x0406;
const QUIET: u16 = 0x0402;

/// A scratch host that shows the recorded function and the decoy, each on `vfio-pci` with a `config` of its own whose command register reads `recorded` and [`LIVE`] and whose capability list shows a PCI Express capability with nothing pending.
fn two_functions(recorded: u16) -> (Host, std::path::PathBuf) {
    let (host, root) = host();
    for (bdf, command) in [(RECORDED, recorded), (DECOY, LIVE)] {
        bound(&host, bdf, VFIO);
        function_files(&host.pci(bdf), command, Some(false));
    }
    (host, root)
}

/// The command registers of the recorded function and of the decoy, as their files read.
fn registers(host: &Host) -> [Option<u16>; 2] {
    [RECORDED, DECOY].map(|bdf| {
        let config = std::fs::read(host.pci(bdf).join("config")).ok()?;
        Some(u16::from_le_bytes([*config.get(4)?, *config.get(5)?]))
    })
}

/// The opener of the cases: the file-backed register of the function at the address it is asked for, so that a claim's choice of an address decides which file it holds.
fn file_backed(host: &Host, bdf: &str) -> std::io::Result<Command> {
    Command::file_backed(&host.pci(bdf))
}

/// A claim takes the function at the inventory's own address and no other. It reads the inventory's freshness first, then the function's driver link and its PCI id, and opens the command register last, so each refusal ahead of the open opens nothing: a stale inventory, a boot ID that a mount covers, one that records no interface, one that records a storage controller beside its interface, though that interface stands on `vfio-pci`, a function on the kernel's driver, an address where no function stands, and an address that shows another device than an ENA on `vfio-pci`, by its device ID or by its vendor's; the ENA's second ID is claimed as its first is. The process's own opener is the judged one, which refuses the scratch host's ordinary file by its read of the descriptor.
///
/// The case rejects a claim fixed to an address, one that takes the host's IDs from files a mount covers, one that skips the driver link and so takes a function another driver serves, one that opens ahead of its checks, one that goes to another function where the recorded one is absent, one that takes whatever device stands on `vfio-pci` at the recorded address, one that reads the device's ID without its vendor's, one that takes an owner's inventory, whose controller the start's environment would be allowed with no claim over it, and one that turns the ENA's second ID away.
#[test]
fn a_claim_takes_the_recorded_function_on_vfio_pci_and_refuses_every_other_record() {
    let (host, root) = two_functions(LIVE);
    let opened = std::cell::Cell::new(0);
    let counted = |host: &Host, bdf: &str| {
        opened.set(opened.get() + 1);
        file_backed(host, bdf)
    };
    let recorded = mappings(false);
    let claimed = claim(&host, &recorded, counted).expect("the recorded function is claimed");
    assert_eq!(
        (claimed.bdf(), claimed.mac()),
        (RECORDED, [0x0a, 0x11, 0x22, 0x33, 0x44, 0x55])
    );
    assert_eq!(opened.take(), 1, "one open, of the recorded function");

    let mut stale = mappings(false);
    stale.boot = "earlier".into();
    let mut no_interface = mappings(true);
    no_interface.eni = None;
    let mut elsewhere = mappings(false);
    elsewhere.eni.as_mut().unwrap().eni.bdf = "0000:00:08.0".into();
    let owner = mappings(true);
    let refusals = [
        (
            "a stale inventory",
            &stale,
            DataplaneError::Inventory("boot"),
        ),
        ("no interface", &no_interface, DataplaneError::NoEni),
        (
            "a controller beside the interface",
            &owner,
            DataplaneError::Inventory("role"),
        ),
        (
            "no function at the address",
            &elsewhere,
            DataplaneError::Inventory("binding"),
        ),
    ];
    for (what, inventory, refusal) in refusals {
        let refused = claim(&host, inventory, counted).map(drop);
        assert_eq!(refused, Err(refusal), "{what}");
        assert_eq!(opened.take(), 0, "{what}: nothing is opened");
    }
    // The recorded address shows another device, an NVMe controller's ID, still on `vfio-pci`.
    let device = host.pci(RECORDED).join("device");
    std::fs::write(&device, "0x8061\n").unwrap();
    let refused = claim(&host, &recorded, counted).map(drop);
    let other = DataplaneError::Inventory("device");
    assert_eq!(refused, Err(other), "another device at the address");
    assert_eq!(
        opened.take(),
        0,
        "another device at the address: nothing is opened"
    );
    // The ENA's second ID at the address is an ENA as well, and is claimed.
    std::fs::write(&device, "0xec21\n").unwrap();
    let second = claim(&host, &recorded, counted).map(drop);
    assert_eq!(second, Ok(()), "the ENA's second ID");
    assert_eq!(opened.take(), 1, "the ENA's second ID: one open");
    std::fs::write(&device, "0xec20\n").unwrap();
    // The ENA's first ID under another vendor is another maker's device.
    let vendor = host.pci(RECORDED).join("vendor");
    std::fs::write(&vendor, "0x8086\n").unwrap();
    let refused = claim(&host, &recorded, counted).map(drop);
    let maker = DataplaneError::Inventory("device");
    assert_eq!(refused, Err(maker), "the ENA's ID under another vendor");
    assert_eq!(
        opened.take(),
        0,
        "the ENA's ID under another vendor: nothing is opened"
    );
    std::fs::write(&vendor, "0x1d0f\n").unwrap();
    // A mount covers the boot ID, so the file the host shows there is not shown to be the kernel's.
    mounted(
        &host,
        &format!("{TABLE}tmpfs /proc/sys/kernel/random tmpfs rw 0 0\n"),
    );
    let refused = claim(&host, &recorded, counted).map(drop);
    let covered = DataplaneError::Inventory("host");
    assert_eq!(refused, Err(covered), "a boot ID under a mount");
    assert_eq!(
        opened.take(),
        0,
        "a boot ID under a mount: nothing is opened"
    );
    mounted(&host, TABLE);
    bound(&host, RECORDED, "ena");
    let refused = claim(&host, &recorded, counted).map(drop);
    let unbound = DataplaneError::Inventory("binding");
    assert_eq!(refused, Err(unbound), "a function on the kernel's driver");
    assert_eq!(
        opened.take(),
        0,
        "a function on the kernel's driver: nothing is opened"
    );
    bound(&host, RECORDED, VFIO);
    let judged = claim(&host, &recorded, Command::open).map(drop);
    let not_sysfs = PortError::Pci(std::io::ErrorKind::InvalidInput);
    assert_eq!(
        judged,
        Err(DataplaneError::Port(not_sysfs)),
        "the judged open"
    );
    assert_eq!(
        registers(&host),
        [Some(LIVE), Some(LIVE)],
        "no claim writes"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_claim_holds_the_recorded_function_to_the_record_s_mark_and_passes_a_record_with_none() {
    let (host, root) = two_functions(LIVE);
    let opened = std::cell::Cell::new(0);
    let counted = |host: &Host, bdf: &str| {
        opened.set(opened.get() + 1);
        file_backed(host, bdf)
    };
    let stamp = |mark: &str| {
        let file = host.pci(RECORDED).join(crate::bind::INSTANCE_MARK);
        std::fs::write(file, mark).unwrap();
    };
    let mut marked = mappings(false);
    marked.marks.eni = Some(crate::bind::InstanceMark::of(4712));
    stamp("4712\n");
    let own = claim(&host, &marked, counted).map(drop);
    assert_eq!(own, Ok(()), "the function of the record's mark");
    assert_eq!(opened.take(), 1, "one open, of the recorded function");
    for (what, shown) in [
        ("another interface at the address", "4713\n"),
        ("a function that shows no mark", "none\n"),
    ] {
        stamp(shown);
        let refused = claim(&host, &marked, counted).map(drop);
        let function = DataplaneError::Inventory("function");
        assert_eq!(refused, Err(function), "{what}");
        assert_eq!(opened.take(), 0, "{what}: nothing is opened");
        let unmarked = claim(&host, &mappings(false), counted).map(drop);
        assert_eq!(unmarked, Ok(()), "{what}: a record that states no mark");
        assert_eq!(opened.take(), 1, "{what}: a record that states no mark");
    }
    assert_eq!(
        registers(&host),
        [Some(LIVE), Some(LIVE)],
        "no claim writes"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn an_owner_s_record_is_held_to_its_interface_s_mark_and_passes_with_no_interface_or_no_mark() {
    let (host, root) = two_functions(LIVE);
    let stamp = |bdf: &str, mark: &str| {
        let file = host.pci(bdf).join(crate::bind::INSTANCE_MARK);
        std::fs::write(file, mark).unwrap();
    };
    let mut marked = mappings(true);
    marked.marks.nvme = Some(crate::bind::InstanceMark::of(4713));
    marked.marks.eni = Some(crate::bind::InstanceMark::of(4712));
    let mut alone = marked.clone();
    (alone.eni, alone.marks.eni) = (None, None);
    let function = Err(DataplaneError::Inventory("function"));
    stamp(DECOY, "4712\n");
    for (what, shown, held) in [
        ("the interface of the record's mark", "4712\n", Ok(())),
        (
            "another interface at the address",
            "4713\n",
            function.clone(),
        ),
        ("a function that shows no mark", "none\n", function),
    ] {
        stamp(RECORDED, shown);
        assert_eq!(marked_eni(&host, &marked), held, "{what}");
        let passed = marked_eni(&host, &alone);
        assert_eq!(passed, Ok(()), "{what}: a record of a controller alone");
        let passed = marked_eni(&host, &mappings(true));
        assert_eq!(passed, Ok(()), "{what}: a record that states no mark");
    }
    let _ = std::fs::remove_dir_all(root);
}

/// A claimed function's command register is written only where a port of the start's environment holds the function, and it is read only there. Held, the stop clears bus mastering and reads the clear back, on the recorded function alone, and the function is shown stopped only where it then has no request pending: over one whose Transactions Pending stays set, the held stop fails behind its clear. Not held, the stop fails in its own words whatever the register reads, with nothing written: over a register that reads bus mastering off, one that reads it on and one that reads all zeroes, and over a function with a request pending. The same words over the register that reads all zeroes, which a read refuses in other words, show that the stop reads nothing there.
///
/// The case rejects a stop that writes by the recorded address alone, one that passes over a register that reads bus mastering on, one that takes a read of a function no port holds, bus mastering off and no request pending, for its stop, one that takes an all-zero read for bus mastering off, one that writes the decoy, one whose opener goes to a fixed address whatever the inventory records, one that takes bus mastering off for a stop while a request stays pending, and one that waits for the pending request in its clear alone.
#[test]
fn a_claimed_function_is_written_only_where_a_port_holds_it() {
    let recorded = mappings(false);
    let rows = [
        ("a held port", LIVE, true, true, QUIET),
        ("no port, bus mastering off", QUIET, false, false, QUIET),
        ("no port, bus mastering on", LIVE, false, false, LIVE),
        ("no port, all zeroes", 0, false, false, 0),
        ("a held port, all zeroes", 0, true, false, 0),
    ];
    // The two rows over a function whose Transactions Pending stays set, which the others' function never shows.
    let waiting = [
        ("a held port, a request pending", LIVE, true, false, QUIET),
        ("no port, a request pending", QUIET, false, false, QUIET),
    ];
    let rows = rows.map(|row| (row, false));
    let waiting = waiting.map(|row| (row, true));
    let unported = "no port of the start's environment holds the function, so a read shows no stop";
    for ((what, register, held, shown, left), pending) in rows.into_iter().chain(waiting) {
        let (host, root) = two_functions(register);
        set_pending(&host.pci(RECORDED), pending);
        // A wait's pauses run on this thread and take no time.
        let unpaused = |host: &Host, bdf: &str| {
            file_backed(host, bdf).inspect(|command| command.pause_with(|| {}))
        };
        let claimed = claim(&host, &recorded, unpaused).expect("the function is claimed");
        let stopped = claimed.stop(held).map_err(|refused| refused.to_string());
        assert_eq!(stopped.is_ok(), shown, "{what}");
        if !held {
            assert_eq!(stopped, Err(unported.to_owned()), "{what}: nothing is read");
        }
        assert_eq!(registers(&host), [Some(left), Some(LIVE)], "{what}");
        let _ = std::fs::remove_dir_all(root);
    }
    // The inventory records the second function's address: the claim opens that function, and a held stop writes its register alone.
    let (host, root) = two_functions(LIVE);
    let mut second = mappings(false);
    second.eni.as_mut().unwrap().eni.bdf = DECOY.into();
    let claimed = claim(&host, &second, file_backed).expect("the second function is claimed");
    assert_eq!(claimed.bdf(), DECOY);
    assert!(claimed.stop(true).is_ok(), "the second function, held");
    assert_eq!(
        registers(&host),
        [Some(LIVE), Some(QUIET)],
        "the second function: its register alone is written"
    );
    let _ = std::fs::remove_dir_all(root);
}

/// The port attaches only from an inventory of this instance and boot that records an ENI, and only on a host that shows its instance and boot IDs. Under each mount of [`COVERS`] and each state of [`UNSHOWN`] the two files read as the inventory records them and the host's check refuses the inventory that attached. Each state's table reads record by record exactly where the state says so, which tells a table that fails its check from one that is gone or holds a cut record.
#[test]
fn only_a_current_inventory_with_an_eni_attaches() {
    const ID: &str = "native::dataplane_tests::only_a_current_inventory_with_an_eni_attaches";
    super::bringup_tests::also_under_a_refused_temporary_directory(ID, attached_by_inventory);
}

fn attached_by_inventory() {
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
            Some(("i-0123456789abcdef0".to_owned(), BOOT.to_owned())),
            "premise: {file} reads the recorded value under the mount"
        );
        assert_eq!(
            current_eni(&host, &current).err(),
            Some(DataplaneError::Inventory("host")),
            "a mount over {file}"
        );
    }
    std::fs::write(&table, MOUNTS).unwrap();
    assert!(current_eni(&host, &current).is_ok(), "the table restored");
    let unshown = Some(DataplaneError::Inventory("host"));
    let recorded = Some((current.instance.clone(), current.boot.clone()));
    for (state, parsed, enter) in UNSHOWN {
        enter(&host);
        assert_eq!(host.instance_and_boot(), recorded, "premise: {state}");
        let records = host.proc_mounts().is_ok();
        assert_eq!(
            records, parsed,
            "premise: {state}: the table reads record by record"
        );
        assert_eq!(current_eni(&host, &current).err(), unshown, "{state}");
        mounted(&host, TABLE);
    }
    std::fs::remove_dir_all(&root).unwrap();
    assert_eq!(
        current_eni(&host, &current).err(),
        Some(DataplaneError::Inventory("host"))
    );
}

/// The host fixture asks for a root of mode 0700, so no umask leaves it a group or other bit: in a child process of the case's own, whose umask is zero, the fixture's root reads mode 0700. Under a umask of 077 a request of 0777 reads 0700 too, so the check of clear group and other bits beside the attach's case passes on a wider request there; under a umask of zero, in a parent that carries no default ACL, the request reads as it was made. A parent's default ACL stands in the umask's place for a directory made there and can narrow a wider request as a umask does, so the case asserts that the fixture's parent carries none.
///
/// The case rejects a fixture that asks for a wider mode and leaves the umask to narrow it.
#[test]
fn the_host_fixture_s_root_reads_mode_0700_under_an_open_umask() {
    const ID: &str =
        "native::dataplane_tests::the_host_fixture_s_root_reads_mode_0700_under_an_open_umask";
    crate::exact_child::run(ID, std::time::Duration::from_secs(60), || {
        // SAFETY: `umask` takes the mask by value, reads no memory and changes the calling process's file mode creation mask alone. The child runs this one case, so no other case sees the changed mask, and the second call's answer is asserted below as the premise.
        let umask = unsafe {
            libc::umask(0);
            libc::umask(0)
        };
        assert_eq!(umask, 0, "premise: the child's umask");
        let (_, root) = host();
        let parent = root
            .parent()
            .expect("the fixture's root stands in its base");
        let inherits = HeldDirectory::open(parent).and_then(|held| held.inherits_acl());
        let inherits = inherits.map_err(|error| error.kind());
        let mode = std::fs::symlink_metadata(&root).unwrap().mode() & 0o777;
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(
            inherits,
            Ok(false),
            "premise: the fixture's parent carries no default ACL"
        );
        assert_eq!(mode, 0o700, "the fixture's root: {mode:o}");
    });
}

#[test]
fn several_owners_devices_are_the_drive_s_controller_and_each_owner_s_function_or_a_refusal() {
    let (host, root) = host();
    let drive = || Mappings {
        eni: None,
        ..mappings(true)
    };
    let owner = |bdf: &str| {
        let mut record = mappings(false);
        record.eni.as_mut().unwrap().eni.bdf = bdf.into();
        record
    };
    let at = |device: u8| PciAddress {
        domain: 0,
        bus: 0,
        device,
        function: 0,
    };
    let two = [owner("0000:00:06.0"), owner("0000:00:07.0")];
    let devices = owners_devices(&host, &drive(), &two);
    assert_eq!(devices, Ok(vec![at(0x1f), at(6), at(7)]));
    assert_eq!(owners_devices(&host, &drive(), &[]), Ok(vec![at(0x1f)]));

    let refused =
        |drive: &Mappings, owners: &[Mappings]| owners_devices(&host, drive, owners).err();
    let inventory = |named: &'static str| Some(DataplaneError::Inventory(named));
    let with = |change: fn(&mut Mappings)| {
        let mut record = owner("0000:00:07.0");
        change(&mut record);
        [owner("0000:00:06.0"), record]
    };
    assert_eq!(refused(&mappings(true), &two), inventory("role"));
    assert_eq!(refused(&mappings(false), &two), inventory("drive"));
    let controller = with(|record| record.nvme = mappings(true).nvme);
    assert_eq!(refused(&drive(), &controller), inventory("role"));
    let bare = with(|record| record.eni = None);
    assert_eq!(refused(&drive(), &bare), Some(DataplaneError::NoEni));
    let foreign = with(|record| record.instance = "i-0fffffffffffffff0".into());
    assert_eq!(refused(&drive(), &foreign), inventory("instance"));
    let stale = with(|record| record.boot = OTHER_BOOT.into());
    assert_eq!(refused(&drive(), &stale), inventory("boot"));
    let marked = with(|record| record.marks.eni = Some(crate::bind::InstanceMark::of(4712)));
    assert_eq!(refused(&drive(), &marked), inventory("function"));
    let twice = [owner("0000:00:06.0"), owner("0000:00:06.0")];
    assert_eq!(refused(&drive(), &twice), inventory("shared"));
    let beside = [owner("0000:00:06.0"), owner("0000:00:1f.0")];
    assert_eq!(refused(&drive(), &beside), inventory("shared"));
    let unparsed = [owner("0000:00:06.0"), owner("eth1")];
    assert_eq!(refused(&drive(), &unparsed), inventory("address"));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_packet_pools_of_four_owners_and_of_one_carry_fifteen_names_that_the_library_holds_whole() {
    const HELD: usize = 25;
    let one = POOLS.map(|pool| pool.to_owned());
    let every: Vec<_> = (0..4).flat_map(owner_pools).chain(one).collect();
    let apart: std::collections::BTreeSet<_> = every.iter().collect();
    assert_eq!(apart.len(), 15, "{every:?}");
    assert!(
        every.iter().all(|name| name.count_bytes() <= HELD),
        "{every:?}"
    );
    assert_eq!(
        owner_pools(2),
        [c"kestrike-hdr.2", c"kestrike-pay.2", c"kestrike-rx.2"].map(ToOwned::to_owned)
    );
}
