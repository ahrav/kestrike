//! A bind request whose peer names no single station.
//!
//! A peer names no single station where it is the unspecified address, a loopback address, a multicast
//! address or the limited broadcast address. The request refuses such a peer as it refuses a peer list of no
//! entry or of too many: with `BindError::Request`, ahead of every check of a device. The ENI's own address
//! is held to the same four classes and, alone, to its subnet, so a unicast peer outside that subnet stays
//! admitted and is reached through the subnet's router.
//!
//! Each case binds through the fixture host and its fake kernel, and the first two bind the fixture's ENI
//! alone, in 10.0.1.0/24, through `Binder::bind`. There the ENI's neighbor table holds a reachable peer of
//! the subnet and a `STALE` router that answers its solicitation. A peer outside the subnet resolves through
//! the router, whatever its class, so a bind that reached its next hops would flush the router's entry,
//! solicit the router, publish its record and move the ENI. The fake kernel's logs are the reference for what
//! a bind did: each command line it ran, each solicitation and each driver write. The last two cases hold
//! the same refusal for the two other shapes of a bind: one of a volume beside the ENI, whose checks the
//! request's check stands ahead of, and one behind a reboot, through `Binder::bind_earlier`, which leaves
//! the record of the earlier boot as it stood.

use std::fs;
use std::net::Ipv4Addr;

use super::binder::{BindRequest, EniRequest, mappings_path};
use super::binder_tests::{
    ALLOWLISTED, kernel_logs, new_binder, observed, rebooted, stale_gateway,
};
use super::fixture::{BDF, ENI, ENI_BDF, FakeMetadata, Fixture, VOLUME};
use super::kind::DeviceRequest;
use super::mappings::Mappings;

/// The router of the fixture ENI's subnet, the next hop of every peer outside 10.0.1.0/24.
const ROUTER: Ipv4Addr = Ipv4Addr::new(10, 0, 1, 1);
/// The MAC the router answers its solicitation with.
const ROUTER_MAC: &str = "0a:00:00:00:01:01";
/// A peer of the ENI's subnet, which the neighbor table holds as reachable.
const NEAR: Ipv4Addr = Ipv4Addr::new(10, 0, 1, 9);
/// A unicast peer outside the ENI's subnet: 10.0.2.7 differs from 10.0.1.0/24 in its third octet.
const ROUTED: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 7);
/// The ID of a volume that no controller of the fixture carries: the fixture's one controller carries
/// `vol-0123456789abcdef0`.
const ABSENT_VOLUME: &str = "vol-0fedcba9876543210";

/// The addresses directly outside the four classes, each of which names one station by the classes'
/// definitions in the doc of [`STATIONLESS`] and lies outside 10.0.1.0/24:
///
/// - `0.0.0.1`: one above the unspecified address, with one bit set.
/// - `126.255.255.255` and `128.0.0.0`: the last address whose first octet is 126 and the first whose first
///   octet is 128, the neighbors of 127.0.0.0/8 on either side.
/// - `223.255.255.255` and `240.0.0.0`: their first octets are 223, `0b1101_1111`, and 240, `0b1111_0000`, so
///   the top four bits of neither are `1110`. They are the neighbors of 224.0.0.0/4 on either side, and
///   `240.0.0.0` has 28 zero bits, so it is not the limited broadcast address.
const EDGES: [(&str, Ipv4Addr); 5] = [
    (
        "the address above the unspecified address",
        Ipv4Addr::new(0, 0, 0, 1),
    ),
    (
        "the last address below the loopback block",
        Ipv4Addr::new(126, 255, 255, 255),
    ),
    (
        "the first address above the loopback block",
        Ipv4Addr::new(128, 0, 0, 0),
    ),
    (
        "the last address below the multicast block",
        Ipv4Addr::new(223, 255, 255, 255),
    ),
    (
        "the first address above the multicast block",
        Ipv4Addr::new(240, 0, 0, 0),
    ),
];

/// The addresses that name no single station, each with its class. The classes are worked here from their
/// definitions and not read from the function the binder calls:
///
/// - `0.0.0.0`: all 32 bits zero, the unspecified address, which stands for "this host" and names no other
///   (RFC 1122, section 3.2.1.3, case (a)).
/// - `127.0.0.0` and `127.255.255.255`: the first octet of both is 127, so both lie in 127.0.0.0/8, whose
///   addresses loop back inside a host (RFC 1122, section 3.2.1.3, case (g)). They are the block's first
///   and last address, 127 followed by 24 zero bits and by 24 one bits.
/// - `224.0.0.0` and `239.255.255.255`: their first octets are 224, `0b1110_0000`, and 239, `0b1110_1111`,
///   so the top four bits of both are `1110`, which mark a host group, a multicast address (RFC 1112,
///   section 4). They are the first and the last address of that block, 224.0.0.0/4.
/// - `255.255.255.255`: all 32 bits one, the limited broadcast address, which names every host of the
///   connected network (RFC 1122, section 3.2.1.3, case (c)).
const STATIONLESS: [(&str, Ipv4Addr); 6] = [
    ("the unspecified address", Ipv4Addr::new(0, 0, 0, 0)),
    ("the first loopback address", Ipv4Addr::new(127, 0, 0, 0)),
    (
        "the last loopback address",
        Ipv4Addr::new(127, 255, 255, 255),
    ),
    ("the first multicast address", Ipv4Addr::new(224, 0, 0, 0)),
    (
        "the last multicast address",
        Ipv4Addr::new(239, 255, 255, 255),
    ),
    (
        "the limited broadcast address",
        Ipv4Addr::new(255, 255, 255, 255),
    ),
];

/// What one bind answered and left behind, as plain values.
#[derive(Debug, PartialEq, Eq)]
struct Left {
    /// The next hops of the record the bind returned, or the refusal's debug text.
    answer: Result<Vec<(Ipv4Addr, [u8; 6])>, String>,
    /// Every command line the fake kernel ran: each `ip` listing and each neighbor flush.
    runs: Vec<String>,
    /// Every solicitation the fake kernel saw.
    solicits: Vec<String>,
    /// Every driver write the fake kernel logged, as `(path, value)`.
    writes: Vec<(String, String)>,
    /// The ENI's driver and driver override behind the bind.
    eni: (Option<String>, Option<String>),
    /// The next hops of the record at the state directory's `mappings`, where one stands.
    recorded: Option<Vec<(Ipv4Addr, [u8; 6])>>,
    /// Whether the directory of the device locks exists, which the first device lock creates.
    device_locks: bool,
}

/// Binds the fixture's ENI alone toward `peers`, over the neighbor table of a reachable [`NEAR`] and a
/// `STALE` router that answers its solicitation with [`ROUTER_MAC`].
fn bind_toward(peers: &[Ipv4Addr]) -> Left {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    stale_gateway(&fixture);
    binder
        .kernel
        .answers
        .borrow_mut()
        .insert(ROUTER, ROUTER_MAC);
    let manifest = Fixture::manifest_of(&fixture.host);
    let metadata = FakeMetadata::new();
    let answer = binder.bind(&BindRequest {
        device: None,
        eni: Some(EniRequest {
            id: ENI,
            peers,
            metadata: &metadata,
        }),
        posture: ALLOWLISTED,
        wc: &manifest,
        others: &[],
    });
    let next_hops = |mappings: Mappings| mappings.eni.map(|binding| binding.next_hops);
    Left {
        answer: answer
            .map(|mappings| next_hops(mappings).unwrap_or_default())
            .map_err(|refusal| format!("{refusal:?}")),
        runs: binder.kernel.runs.borrow().clone(),
        solicits: binder.kernel.solicits.borrow().clone(),
        writes: binder.kernel.writes.borrow().clone(),
        eni: observed(&fixture, ENI_BDF),
        recorded: Mappings::read(&mappings_path(&fixture.state_dir()))
            .ok()
            .and_then(next_hops),
        device_locks: fixture.device_locks().exists(),
    }
}

/// A bind whose peer list holds one address of [`STATIONLESS`], alone, behind a peer of the subnet and a
/// routed peer, or ahead of them, is refused with `Request` and has no effect: the kernel ran no command,
/// so the bind listed nothing and flushed no neighbor entry, it saw no solicitation and no driver write, the
/// ENI stays on `ena` with no override, no record stands, and no device lock was taken. A bind that admitted
/// such a peer would go through over this fixture: the address lies outside 10.0.1.0/24, so its next hop is
/// the router, which answers.
///
/// A request that tested its first peer alone would admit the rows whose address stands last. One that
/// refused behind the next-hop resolution would leave the flush and the solicitation in the kernel's logs,
/// and one that refused behind the record's publication would leave the record.
#[test]
fn a_bind_whose_peer_names_no_single_station_is_refused_at_the_request_and_changes_nothing() {
    let refused = Left {
        answer: Err("Request".to_owned()),
        runs: Vec::new(),
        solicits: Vec::new(),
        writes: Vec::new(),
        eni: (Some("ena".to_owned()), None),
        recorded: None,
        device_locks: false,
    };
    let mut wrong = Vec::new();
    for (class, address) in STATIONLESS {
        let places: [(&str, Vec<Ipv4Addr>); 3] = [
            ("alone", vec![address]),
            ("last", vec![NEAR, ROUTED, address]),
            ("first", vec![address, NEAR, ROUTED]),
        ];
        for (place, peers) in places {
            let left = bind_toward(&peers);
            if left != refused {
                wrong.push((class, address, place, left));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "(the class, the address, its place among the peers, what the bind answered and left): {wrong:#?}"
    );
}

/// The control over the same fixture: a bind toward the one peer [`ROUTED`], a unicast address outside the
/// ENI's subnet, goes through. Its next hop is the router, whose stale entry the bind flushes and whose
/// answer to the one solicitation it records, so the record it returns and the record it leaves both hold
/// the peer under [`ROUTER_MAC`], and the ENI sits on `vfio-pci`. A request that held its peers to the ENI's
/// subnet, as the ENI's own address is held, would refuse this bind.
///
/// So does a bind toward each address of [`EDGES`], the neighbors of the four classes: each is admitted and
/// recorded under the router's MAC. A class test one address too wide at an edge, as one that took the
/// whole block of first octet 0 for the unspecified address or every address from 224.0.0.0 up for
/// multicast, would refuse the row of that edge.
#[test]
fn a_bind_of_a_routed_unicast_peer_outside_the_eni_s_subnet_goes_through() {
    let left = bind_toward(&[ROUTED]);
    let hop = vec![(ROUTED, [0x0a, 0, 0, 0, 1, 1])];
    assert_eq!(left.answer, Ok(hop.clone()), "the bind's answer");
    assert_eq!(left.recorded, Some(hop), "the record the bind left");
    assert_eq!(
        left.runs
            .iter()
            .filter(|run| run.contains("neigh flush"))
            .collect::<Vec<_>>(),
        ["ip -4 neigh flush to 10.0.1.1 dev ens6"],
        "the resolution flushed the router's stale entry, and no other"
    );
    assert_eq!(
        left.solicits,
        ["10.0.1.1 dev ens6"],
        "the one round solicited the router"
    );
    assert_eq!(
        left.eni,
        (Some("vfio-pci".to_owned()), Some("vfio-pci".to_owned())),
        "the ENI moved to vfio-pci"
    );
    assert!(!left.writes.is_empty(), "the bind wrote driver attributes");
    assert!(left.device_locks, "the bind took its device lock");
    let mut wrong = Vec::new();
    for (edge, address) in EDGES {
        let left = bind_toward(&[address]);
        let hop = Some(vec![(address, [0x0a, 0, 0, 0, 1, 1])]);
        if (left.answer.clone().ok(), left.recorded.clone()) != (hop.clone(), hop) {
            wrong.push((edge, address, left));
        }
    }
    assert!(
        wrong.is_empty(),
        "(the edge, the address, what the bind answered and left): {wrong:#?}"
    );
}

/// The request's check stands ahead of the volume's checks as it stands ahead of the ENI's. A bind of a
/// volume and the fixture's ENI toward a peer of the subnet and one address of [`STATIONLESS`] answers
/// `Request` and leaves the kernel's four logs empty (no driver write, no command run, no solicitation and
/// no open of a group file), the fixture's controller and its ENI on their kernel drivers with no override,
/// no record and no directory of device locks. The volume is the fixture's own and then
/// [`ABSENT_VOLUME`].
///
/// A request that tested its peers behind the volume's preflight would answer that preflight's refusal in
/// the place of `Request` wherever the preflight refuses: for [`ABSENT_VOLUME`] on every host, since no
/// controller carries its serial, and for the fixture's own volume on a host whose process table the in-use
/// check cannot read.
#[test]
fn a_bind_of_a_volume_and_an_eni_whose_peer_names_no_single_station_is_refused_ahead_of_the_volume_s_checks()
 {
    let refused = (
        Err("Request".to_owned()),
        [0; 4],
        [
            (Some("nvme".to_owned()), None),
            (Some("ena".to_owned()), None),
        ],
        false,
        false,
    );
    let mut wrong = Vec::new();
    for volume in [VOLUME, ABSENT_VOLUME] {
        for (class, address) in STATIONLESS {
            let fixture = Fixture::new(4096);
            let binder = new_binder(&fixture);
            let manifest = Fixture::manifest_of(&fixture.host);
            let metadata = FakeMetadata::new();
            let answer = binder.bind(&BindRequest {
                device: Some(DeviceRequest::ebs(volume)),
                eni: Some(EniRequest {
                    id: ENI,
                    peers: &[NEAR, address],
                    metadata: &metadata,
                }),
                posture: ALLOWLISTED,
                wc: &manifest,
                others: &[],
            });
            let left = (
                answer.map(|_| ()).map_err(|refusal| format!("{refusal:?}")),
                kernel_logs(&binder),
                [observed(&fixture, BDF), observed(&fixture, ENI_BDF)],
                mappings_path(&fixture.state_dir()).exists(),
                fixture.device_locks().exists(),
            );
            if left != refused {
                wrong.push((volume, class, address, left));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "(the volume, the class, the address, and what the bind answered, logged and left: its answer, the \
         counts of the kernel's four logs, the two devices' drivers and overrides, whether a record stands \
         and whether the directory of device locks stands): {wrong:#?}"
    );
}

/// The bind behind a reboot passes the same check. Over a record of an earlier boot that names the ENI
/// alone, `Binder::bind_earlier` toward a peer of the subnet and one address of [`STATIONLESS`] answers
/// `Request`: the record of the earlier boot stands byte for byte, the kernel's four logs hold the counts
/// they held ahead of the call, and the ENI stays on `ena` with no override.
///
/// A binder that held its peers to the classes in the entry of a bind without the option alone
/// (`bind_captured`) would bind here: the address lies outside 10.0.1.0/24, the router answers for it, and
/// the bind's own record would take the place of the earlier boot's.
#[test]
fn a_bind_behind_a_reboot_whose_peer_names_no_single_station_is_refused_and_the_earlier_record_stays_byte_for_byte()
 {
    let mut wrong = Vec::new();
    for (class, address) in STATIONLESS {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        let earlier = rebooted(&fixture, &binder, (false, true));
        let logged = kernel_logs(&binder);
        let manifest = Fixture::manifest_of(&fixture.host);
        let metadata = FakeMetadata::new();
        let (answer, ..) = binder.bind_earlier(&BindRequest {
            device: None,
            eni: Some(EniRequest {
                id: ENI,
                peers: &[NEAR, address],
                metadata: &metadata,
            }),
            posture: ALLOWLISTED,
            wc: &manifest,
            others: &[],
        });
        let left = (
            answer.map(|_| ()).map_err(|refusal| format!("{refusal:?}")),
            fs::read(mappings_path(&fixture.state_dir())).ok() == Some(earlier),
            (kernel_logs(&binder), logged),
            observed(&fixture, ENI_BDF),
        );
        let refused = (
            Err("Request".to_owned()),
            true,
            (logged, logged),
            (Some("ena".to_owned()), None),
        );
        if left != refused {
            wrong.push((class, address, left));
        }
    }
    assert!(
        wrong.is_empty(),
        "(the class, the address, and what the bind answered and left: its answer, whether the earlier \
         boot's record stands byte for byte, the counts of the kernel's four logs behind the call and ahead \
         of it, and the ENI's driver and override): {wrong:#?}"
    );
}
