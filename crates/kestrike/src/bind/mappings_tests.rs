//! The mappings file format, its atomic write, and the stale-file checks.

use std::fs;
use std::num::NonZeroU32;

use super::eni::{Eni, NetState};
use super::fixture::{Live, in_own_working_directory};
use super::host::serial_of;
use super::kind::DeviceKind;
use super::lock::OwnerLock;
use super::mappings::{EniBinding, Mappings, MappingsError, Marks, NvmeBinding};
use super::wc::{WcManifest, WcModule};

pub(crate) fn sample(original_override: Option<&str>) -> Mappings {
    Mappings {
        instance: "i-0123456789abcdef0".into(),
        boot: "6f2a9a1c-0000-4000-8000-000000000001".into(),
        wc: WcManifest {
            kernel: "6.1.0-wc".into(),
            config_sha256: "aa".repeat(32),
            patch: "wc-1".into(),
            modules: vec![WcModule {
                name: "vfio_pci".into(),
                file: "/lib/modules/6.1.0-wc/extra/vfio-pci.ko".into(),
                sha256: "bb".repeat(32),
                srcversion: "4C1D2E3F4A5B6C7D8E9F0A1".into(),
            }],
        },
        nvme: Some(NvmeBinding {
            volume: "vol-0123456789abcdef0".into(),
            bdf: "0000:00:1f.0".into(),
            nsid: 1,
            sector_size: 512,
            capacity: 64 << 30,
            original_driver: "nvme".into(),
            original_override: original_override.map(str::to_owned),
            kind: DeviceKind::Ebs,
            serial: "vol0123456789abcdef0".into(),
            pci: (0x1d0f, 0x8061),
        }),
        eni: None,
        marks: Marks::default(),
    }
}

pub(crate) fn marked(record: Mappings) -> Mappings {
    let marks = Marks {
        nvme: record.nvme.as_ref().map(|_| super::InstanceMark::of(4711)),
        eni: record.eni.as_ref().map(|_| super::InstanceMark::of(4712)),
    };
    Mappings { marks, ..record }
}

pub(crate) fn eni(next_hops: usize) -> EniBinding {
    EniBinding {
        eni: Eni {
            id: "eni-0123456789abcdef0".into(),
            mac: [0x0a, 0x11, 0x22, 0x33, 0x44, 0x55],
            ipv4: [10, 0, 1, 5].into(),
            subnet: "subnet-0123".into(),
            cidr: ([10, 0, 1, 0].into(), 24),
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
            addresses: vec!["10.0.1.5/24 brd 10.0.1.255 metric 1003 noprefixroute".into()],
            routes: vec![
                "10.0.1.0/24 proto kernel scope link src 10.0.1.5".into(),
                "10.9.0.0/16 via 10.0.1.1".into(),
            ],
        },
        next_hops: (0..next_hops)
            .map(|at| {
                (
                    [10, 0, 1, 9 + at as u8].into(),
                    [0x0a, 0, 0, 0, 1, at as u8],
                )
            })
            .collect(),
    }
}

/// `text` with its one `from` replaced by `to`.
pub(crate) fn replaced_once(text: &str, from: &str, to: &str) -> String {
    assert_eq!(
        text.matches(from).count(),
        1,
        "premise: the record holds {from:?} once: {text}"
    );
    text.replace(from, to)
}

/// Owner and client files round-trip: the controller with the ENI, the ENI alone with no or several next hops, and an empty route list.
#[test]
fn owner_and_client_files_round_trip() {
    let dir = scratch("sections");
    let path = dir.join("mappings");
    let mut owner = sample(None);
    owner.eni = Some(eni(2));
    let mut client = sample(None);
    client.nvme = None;
    client.eni = Some(eni(1));
    let mut bare = client.clone();
    let quiet = bare.eni.as_mut().unwrap();
    quiet.net = NetState {
        mtu: NonZeroU32::new(1500).unwrap(),
        up: false,
        addresses: vec!["10.0.1.5/24".into()],
        routes: Vec::new(),
    };
    quiet.next_hops.clear();
    for mappings in [owner, client, bare] {
        mappings.write(&path).unwrap();
        assert_eq!(Mappings::read(&path).unwrap(), mappings);
    }
    let mut forged = sample(None);
    let mut route = eni(1);
    route.net.routes.push("10.8.0.0/16;default".into());
    forged.eni = Some(route);
    assert!(
        forged.write(&dir.join("forged")).is_err(),
        "a list item cannot forge another"
    );
    fs::remove_dir_all(dir).unwrap();
}

/// A file with no device, or with a device section missing a field, is refused naming it.
#[test]
fn incomplete_sections_are_refused() {
    let dir = scratch("incomplete");
    let path = dir.join("mappings");
    let mut owner = sample(None);
    owner.eni = Some(eni(1));
    owner.write(&path).unwrap();
    let good = fs::read_to_string(&path).unwrap();
    let only_head: String = good
        .lines()
        .filter(|line| !line.starts_with("nvme.") && !line.starts_with("eni."))
        .map(|line| format!("{line}\n"))
        .collect();
    let cases = [
        (only_head, "device"),
        (good.replace("eni.netdev=ens6\n", ""), "eni.netdev"),
        (good.replace("eni.mtu=9001\n", ""), "eni.mtu"),
        (good.replace("eni.mtu=9001", "eni.mtu=0"), "eni.mtu"),
        (good.replace("eni.mtu=9001", "eni.mtu=jumbo"), "eni.mtu"),
        (
            good.replace("eni.mtu=9001", "eni.mtu=4294967296"),
            "eni.mtu",
        ),
        (good.replace("eni.up=1", "eni.up=yes"), "eni.up"),
        (
            good.replace("eni.mac=0a:11:22:33:44:55", "eni.mac=0a:11"),
            "eni.mac",
        ),
        (
            good.replace("eni.ipv4=10.0.1.5", "eni.ipv4=10.0.1"),
            "eni.ipv4",
        ),
        (good.replace("@0a:00:00:00:01:00", "@zz"), "eni.next_hops"),
        (
            good.replace("eni.original_driver=ena", "eni.original_driver=e/na"),
            "eni.original_driver",
        ),
        (good.replace("wc.patch=wc-1\n", ""), "wc.patch"),
        (good.replace(":4C1D2E3F4A5B6C7D8E9F0A1", ""), "wc.modules"),
    ];
    for (text, field) in cases {
        fs::write(&path, text).unwrap();
        assert!(
            matches!(Mappings::read(&path), Err(MappingsError::Format(f)) if f == field),
            "{field}"
        );
    }
    fs::remove_dir_all(dir).unwrap();
}

/// The next hops read from a valid owner file whose `eni.next_hops` value is `hops` in place of the two next
/// hops the writer recorded, every other line as the writer left it.
fn read_with_next_hops(
    name: &str,
    hops: &str,
) -> Result<Vec<(std::net::Ipv4Addr, [u8; 6])>, MappingsError> {
    let dir = scratch(name);
    let path = dir.join("mappings");
    let mut owner = sample(None);
    owner.eni = Some(eni(2));
    owner.write(&path).unwrap();
    let good = fs::read_to_string(&path).unwrap();
    let written = "eni.next_hops=10.0.1.9@0a:00:00:00:01:00;10.0.1.10@0a:00:00:00:01:01";
    assert!(
        good.contains(written),
        "premise: the valid text records its two next hops: {good}"
    );
    fs::write(
        &path,
        good.replace(written, &format!("eni.next_hops={hops}")),
    )
    .unwrap();
    let read = Mappings::read(&path);
    fs::remove_dir_all(dir).unwrap();
    read.map(|read| read.eni.expect("the file records its ENI").next_hops)
}

/// The all-zero MAC names no station. A file that records it as a peer's next hop is refused naming the field:
/// the start's stations would address every datagram to that peer to it.
#[test]
fn a_next_hop_under_the_all_zero_mac_is_refused_naming_the_field() {
    let hops = "10.0.1.9@00:00:00:00:00:00;10.0.1.10@0a:00:00:00:01:01";
    let read = read_with_next_hops("zero-mac", hops);
    assert!(
        matches!(read, Err(MappingsError::Format("eni.next_hops"))),
        "{read:?}"
    );
}

/// A group MAC names every station of its group. The second peer's `0b:00:00:00:01:01` differs from the valid
/// text's `0a:00:00:00:01:01` in the group bit alone, the lowest bit of the first byte, and the file that
/// records it is refused naming the field. The first entry stands as the writer left it, so a decode that
/// holds the first entry alone to the rule admits the file.
#[test]
fn a_next_hop_under_a_group_mac_is_refused_naming_the_field() {
    let hops = "10.0.1.9@0a:00:00:00:01:00;10.0.1.10@0b:00:00:00:01:01";
    let read = read_with_next_hops("group-mac", hops);
    assert!(
        matches!(read, Err(MappingsError::Format("eni.next_hops"))),
        "{read:?}"
    );
}

/// One peer address recorded under two MACs names two stations for one peer, and the start's stations would
/// take the first in the file's order with no line said. The first peer's pair repeats as it stood, which the
/// read admits; the second peer, `10.0.1.10`, then stands under the first peer's MAC, and the file is refused
/// naming the field. The MAC is one the file already holds and the address is not the first, so a decode that
/// asks whether it has seen the MAC at all, or that keeps the first address alone, admits the file.
#[test]
fn a_peer_address_under_two_macs_is_refused_naming_the_field() {
    let hops = "10.0.1.9@0a:00:00:00:01:00;10.0.1.10@0a:00:00:00:01:01;10.0.1.9@0a:00:00:00:01:00;\
                10.0.1.10@0a:00:00:00:01:00";
    let read = read_with_next_hops("two-macs", hops);
    assert!(
        matches!(read, Err(MappingsError::Format("eni.next_hops"))),
        "{read:?}"
    );
}

/// The binder resolves one MAC for each hop address: a peer's own address inside the ENI's subnet, the
/// subnet's router for every peer outside it. `10.0.2.7` and `10.0.3.8` both lie outside `10.0.1.0/24` and
/// leave through `10.0.1.1`, so a file that gives them two MACs names two stations for one hop, and it is
/// refused naming the field. Each address stands once and each MAC names one station, so a decode that holds
/// one MAC for each peer address admits the file.
#[test]
fn two_peers_behind_the_router_under_two_macs_are_refused_naming_the_field() {
    let hops = "10.0.2.7@0a:00:00:00:01:00;10.0.3.8@0a:00:00:00:01:01";
    let read = read_with_next_hops("router-two-macs", hops);
    assert!(
        matches!(read, Err(MappingsError::Format("eni.next_hops"))),
        "{read:?}"
    );
}

/// Two peers behind the router under the router's one MAC are read as written. A peer of the subnet beside a
/// peer behind the router keeps a MAC of its own, since its hop is its own address: a decode that held every
/// next hop of a file to one MAC, or to the router's, refuses the second text.
#[test]
fn peers_behind_the_router_share_its_mac_and_a_peer_of_the_subnet_keeps_its_own() {
    let (router, own) = ([0x0a, 0, 0, 0, 1, 0], [0x0a, 0, 0, 0, 1, 1]);
    let shared = "10.0.2.7@0a:00:00:00:01:00;10.0.3.8@0a:00:00:00:01:00";
    assert_eq!(
        read_with_next_hops("router-one-mac", shared).unwrap(),
        [
            ([10, 0, 2, 7].into(), router),
            ([10, 0, 3, 8].into(), router)
        ]
    );
    let beside = "10.0.1.9@0a:00:00:00:01:01;10.0.2.7@0a:00:00:00:01:00";
    assert_eq!(
        read_with_next_hops("router-and-subnet", beside).unwrap(),
        [([10, 0, 1, 9].into(), own), ([10, 0, 2, 7].into(), router)]
    );
}

/// The read admits what the writer returns: a pair that repeats with its MAC, as for a peer requested twice,
/// and one MAC under two addresses, as for two peers behind one gateway. The entries are read in the file's
/// order, each repeat as an entry of its own: the first pair twice side by side, and once more behind the
/// second peer in another spelling of the same six bytes, `0:0:0:0:1:0`, since the read compares a peer's
/// MACs as bytes. The gateway's MAC, `00:00:00:00:01:00`, names one station under a first byte of zero: it
/// differs from the refused all-zero MAC in one byte.
#[test]
fn a_repeated_pair_and_one_mac_under_two_addresses_are_read_in_the_file_s_order() {
    let hops = "10.0.1.9@00:00:00:00:01:00;10.0.1.9@00:00:00:00:01:00;10.0.1.10@00:00:00:00:01:00;\
                10.0.1.9@0:0:0:0:1:0";
    let read = read_with_next_hops("admitted-hops", hops).unwrap();
    let gateway = [0, 0, 0, 0, 1, 0];
    assert_eq!(
        read,
        [
            ([10, 0, 1, 9].into(), gateway),
            ([10, 0, 1, 9].into(), gateway),
            ([10, 0, 1, 10].into(), gateway),
            ([10, 0, 1, 9].into(), gateway),
        ]
    );
}

/// A peer at the address of the subnet's router, `10.0.1.1` in `10.0.1.0/24`, is its own hop, and that address
/// is the hop of every peer outside the subnet. So a file that gives it one MAC and a peer behind the router
/// another names two stations for one hop address and is refused naming the field, and a file that gives the
/// two one MAC is read as written. A decode that holds the peers outside the subnet to one MAC, and each peer
/// of the subnet to its own, admits the first text.
#[test]
fn a_peer_at_the_router_s_own_address_shares_the_hop_of_the_peers_behind_the_router() {
    let two = "10.0.1.1@0a:00:00:00:01:00;10.0.2.7@0a:00:00:00:01:01";
    let read = read_with_next_hops("router-address-two-macs", two);
    assert!(
        matches!(read, Err(MappingsError::Format("eni.next_hops"))),
        "{read:?}"
    );
    let router = [0x0a, 0, 0, 0, 1, 0];
    let one = "10.0.1.1@0a:00:00:00:01:00;10.0.2.7@0a:00:00:00:01:00";
    assert_eq!(
        read_with_next_hops("router-address-one-mac", one).unwrap(),
        [
            ([10, 0, 1, 1].into(), router),
            ([10, 0, 2, 7].into(), router)
        ]
    );
}

/// A start addresses each peer to the MAC of the first next hop the record holds under the peer's address
/// (`native::stations`), and over the next hops of a file the read admits that MAC is the address's
/// only one. The text holds a peer of the subnet under a MAC of its own beside two peers behind the router, at
/// two addresses, under the router's MAC, and then the peer of the subnet once more. The second routed peer's
/// MAC and the repeat's are spelled in uppercase, which the read takes as the same bytes. The start is given
/// the three peers in another order than the file's, so stations paired with the recorded MACs by position
/// would address each peer to another's.
#[test]
fn a_start_s_stations_send_each_peer_to_the_one_mac_the_read_admits_for_its_address() {
    let (own, router) = ([0x0a, 0, 0, 0, 1, 1], [0x0a, 0, 0, 0, 1, 0]);
    let hops = "10.0.1.9@0a:00:00:00:01:01;10.0.2.7@0a:00:00:00:01:00;10.0.3.8@0A:00:00:00:01:00;\
                10.0.1.9@0A:00:00:00:01:01";
    let read = read_with_next_hops("stations", hops).unwrap();
    assert_eq!(
        read,
        [
            ([10, 0, 1, 9].into(), own),
            ([10, 0, 2, 7].into(), router),
            ([10, 0, 3, 8].into(), router),
            ([10, 0, 1, 9].into(), own),
        ]
    );
    let mut record = sample(None);
    let mut binding = eni(0);
    binding.next_hops = read;
    record.eni = Some(binding);
    let peers = [
        ([10, 0, 3, 8].into(), 9100),
        ([10, 0, 1, 9].into(), 9200),
        ([10, 0, 2, 7].into(), 9300),
    ];
    let (_, sent) = crate::native::stations(&record, 7000, &peers).unwrap();
    let addressed: Vec<_> = sent
        .iter()
        .map(|station| (station.ip, station.port, station.mac))
        .collect();
    assert_eq!(
        addressed,
        [
            ([10, 0, 3, 8], 9100, router),
            ([10, 0, 1, 9], 9200, own),
            ([10, 0, 2, 7], 9300, router),
        ]
    );
}

/// A client's record, the ENI alone, and an owner's, the ENI beside a controller, each with one next hop. Under
/// a second next hop, the sample's two peers would stand behind the router of a changed subnet under two MACs,
/// and the next hops' rule would refuse a row ahead of the ENI's own fields.
fn layouts() -> [(&'static str, Mappings); 2] {
    let mut owner = sample(None);
    owner.eni = Some(eni(1));
    let mut client = owner.clone();
    client.nvme = None;
    [("a client's record", client), ("an owner's record", owner)]
}

/// The line of the one address the record fixture's ENI saves, as the encoder writes it.
const SAVED: &str = "eni.addresses=10.0.1.5/24 brd 10.0.1.255 metric 1003 noprefixroute\n";

/// The texts a row replaces in a record's text, each with its replacement.
type Replaced<'a> = &'a [(&'a str, &'a str)];

/// What `Mappings::read` and `OwnerLock::mappings` each make of one file: the encoder's text of `record` with
/// each line of `edits` replaced by the text beside it. An answer is `as written` for a read equal to
/// `written`, the field a `Format` refusal names, or what else the read returned.
fn read_by_both(
    record: &Mappings,
    edits: &[(&str, String)],
    written: &Mappings,
) -> [(&'static str, String); 2] {
    let _live = Live::enter();
    let dir = scratch("both-reads");
    let path = dir.join("mappings");
    record.write(&path).unwrap();
    let mut text = fs::read_to_string(&path).unwrap();
    for (line, replacement) in edits {
        text = replaced_once(&text, line, replacement);
    }
    fs::write(&path, &text).unwrap();
    let answer = |read: Result<Mappings, MappingsError>| match read {
        Ok(read) if read == *written => "as written".to_owned(),
        Ok(read) => format!("admitted as {read:?}"),
        Err(MappingsError::Format(field)) => field.to_owned(),
        Err(other) => format!("{other:?}"),
    };
    let by_path = answer(Mappings::read(&path));
    let held = OwnerLock::acquire(&dir).unwrap();
    let locked = answer(held.mappings());
    drop(held);
    fs::remove_dir_all(dir).unwrap();
    [("Mappings::read", by_path), ("OwnerLock::mappings", locked)]
}

/// A record's `eni.ipv4` is an address the ENI can hold in the subnet `eni.cidr` records: one inside that
/// subnet that is none of the unspecified address, a loopback address, a multicast address and the limited
/// broadcast address. Each row replaces those two lines, and
/// the record's one saved address by the row's own so that the saved addresses hold it and the answer turns on
/// the address in its subnet alone,
/// in the encoder's text of a client's and of an owner's record, and the read by the file's path and the read
/// under the owner lock answer alike over the same bytes. `0.0.0.0` lies in `0.0.0.0/24` and is unspecified,
/// `233.252.0.1` lies in `233.252.0.0/24` and is multicast, `127.0.0.1` lies in `127.0.0.0/8` and is a
/// loopback address, `255.255.255.255` lies in `255.255.255.0/24` and is the limited broadcast address, and
/// `198.51.100.5` is of none of the four classes and lies outside `192.0.2.0/24`: each is refused naming the
/// field. `192.0.2.5` in `192.0.2.0/24` is read as written, and so
/// are that subnet's network address `192.0.2.0` and its broadcast address `192.0.2.255`, which the rule does
/// not refuse for being one of the two. A decode that holds the address to its subnet alone admits the four
/// rows of a refused class, one that holds it to the four classes alone admits the row outside its subnet, one
/// that leaves out one class's test admits that class's row, and one that also refused a subnet's
/// network or broadcast address refuses one of the last two.
#[test]
fn an_eni_address_that_is_unspecified_multicast_or_outside_its_recorded_subnet_is_refused_by_both_reads()
 {
    let rows = [
        ("0.0.0.0", "0.0.0.0/24", None),
        ("233.252.0.1", "233.252.0.0/24", None),
        ("198.51.100.5", "192.0.2.0/24", None),
        ("127.0.0.1", "127.0.0.0/8", None),
        ("255.255.255.255", "255.255.255.0/24", None),
        ("192.0.2.5", "192.0.2.0/24", Some([192, 0, 2, 5])),
        ("192.0.2.0", "192.0.2.0/24", Some([192, 0, 2, 0])),
        ("192.0.2.255", "192.0.2.0/24", Some([192, 0, 2, 255])),
    ];
    let mut wrong = Vec::new();
    for (layout, record) in layouts() {
        for (ipv4, cidr, admitted) in rows {
            let mut written = record.clone();
            let binding = written.eni.as_mut().unwrap();
            let address = std::net::Ipv4Addr::from(admitted.unwrap_or([192, 0, 2, 5]));
            binding.eni.ipv4 = address;
            binding.eni.cidr = ([192, 0, 2, 0].into(), 24);
            binding.net.addresses = vec![format!("{address}/24")];
            let expected = match admitted {
                Some(_) => "as written",
                None => "eni.ipv4",
            };
            let edits = [
                ("eni.ipv4=10.0.1.5\n", format!("eni.ipv4={ipv4}\n")),
                ("eni.cidr=10.0.1.0/24\n", format!("eni.cidr={cidr}\n")),
                (SAVED, format!("eni.addresses={ipv4}/24\n")),
            ];
            for (reader, answer) in read_by_both(&record, &edits, &written) {
                if answer != expected {
                    wrong.push(format!("{ipv4} in {cidr}, {layout}, {reader}: {answer}"));
                }
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "(the address in its CIDR, the layout, the reader: its answer) {wrong:#?}"
    );
}

/// A record's `eni.ipv4` is one of the addresses its `eni.addresses` saves. A bind publishes its record only
/// where the device's captured addresses hold the ENI's address, so a record whose saved list lacks it, an
/// empty list among them, is one no bind wrote, and a start would send from an address the record does not
/// show the ENI to hold. The encoder's text of a client's and of an owner's record holds `10.0.1.5` in
/// `10.0.1.0/24` and saves that one address. With `eni.ipv4` alone replaced by `10.0.1.6`, inside the subnet
/// and of no refused class, and with the saved list alone emptied, the read by the file's path and the read
/// under the owner lock each refuse the record naming `eni.ipv4`. With the address and its saved address both
/// replaced by `10.0.1.6` the record is read as written, so the address's change alone is no ground of the
/// refusal. A decode that holds the address to its subnet and its classes alone admits the first two rows.
#[test]
fn an_eni_address_that_the_record_s_saved_addresses_lack_is_refused_by_both_reads() {
    let address = ("eni.ipv4=10.0.1.5\n", "eni.ipv4=10.0.1.6\n");
    let moved = "eni.addresses=10.0.1.6/24 brd 10.0.1.255 metric 1003 noprefixroute\n";
    let rows: [(&str, Replaced<'_>, bool); 3] = [
        (
            "the address changed beside its saved address",
            &[address],
            false,
        ),
        (
            "the saved list emptied",
            &[(SAVED, "eni.addresses=\n")],
            false,
        ),
        (
            "the address and its saved address changed together",
            &[address, (SAVED, moved)],
            true,
        ),
    ];
    let mut wrong = Vec::new();
    for (layout, record) in layouts() {
        let mut written = record.clone();
        let binding = written.eni.as_mut().unwrap();
        binding.eni.ipv4 = [10, 0, 1, 6].into();
        binding.net.addresses = vec!["10.0.1.6/24 brd 10.0.1.255 metric 1003 noprefixroute".into()];
        for (row, edits, admitted) in rows {
            let expected = if admitted { "as written" } else { "eni.ipv4" };
            let edits: Vec<(&str, String)> = (edits.iter())
                .map(|(from, to)| (*from, (*to).to_owned()))
                .collect();
            for (reader, answer) in read_by_both(&record, &edits, &written) {
                if answer != expected {
                    wrong.push(format!("{row}, {layout}, {reader}: {answer}"));
                }
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "(the row, the layout, the reader: its answer) {wrong:#?}"
    );
}

/// A record's `eni.mac` names one station: it is neither all zeros nor a group address, which covers
/// broadcast. Each row replaces that line alone in the encoder's text of a client's and of an owner's record,
/// and the read by the file's path and the read under the owner lock answer alike over the same bytes. The
/// all-zero MAC, the group MAC `01:00:5e:90:10:01` and the broadcast MAC are each refused naming the field;
/// `00:00:5e:00:53:01` is read as written. A decode that refuses the all-zero MAC alone admits the second and
/// the third row.
#[test]
fn an_eni_mac_that_names_no_single_station_is_refused_by_both_reads() {
    let rows = [
        ("00:00:00:00:00:00", "eni.mac"),
        ("01:00:5e:90:10:01", "eni.mac"),
        ("ff:ff:ff:ff:ff:ff", "eni.mac"),
        ("00:00:5e:00:53:01", "as written"),
    ];
    let mut wrong = Vec::new();
    for (layout, record) in layouts() {
        let mut written = record.clone();
        written.eni.as_mut().unwrap().eni.mac = [0x00, 0x00, 0x5e, 0x00, 0x53, 0x01];
        for (mac, expected) in rows {
            let edits = [("eni.mac=0a:11:22:33:44:55\n", format!("eni.mac={mac}\n"))];
            for (reader, answer) in read_by_both(&record, &edits, &written) {
                if answer != expected {
                    wrong.push(format!("{mac}, {layout}, {reader}: {answer}"));
                }
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "(the MAC, the layout, the reader: its answer) {wrong:#?}"
    );
}

fn scratch(name: &str) -> std::path::PathBuf {
    crate::scratch::own_dir(
        &super::fixture::temp_base(),
        &format!("mappings-{name}"),
        0o700,
    )
}

/// Removes the default ACL of `dir`. A directory's default ACL sets each new entry's mode in the process's
/// mask's place, and a scratch directory inherits one from the base it is made under, so a case that holds a
/// create in `dir` to the mask removes it first.
///
/// # Panics
///
/// If `dir` holds a NUL byte, or if the removal fails otherwise than by finding none (`ENODATA`, or `ENOTSUP`
/// on a file system with no ACLs).
fn remove_default_acl(dir: &std::path::Path) {
    use std::os::unix::ffi::OsStrExt;
    let at = std::ffi::CString::new(dir.as_os_str().as_bytes()).expect("the path holds no NUL");
    // SAFETY: both names are NUL-terminated and outlive the call.
    let removed = unsafe { libc::lremovexattr(at.as_ptr(), c"system.posix_acl_default".as_ptr()) };
    let error = std::io::Error::last_os_error();
    let absent = matches!(error.raw_os_error(), Some(libc::ENODATA | libc::ENOTSUP));
    assert!(removed == 0 || absent, "{}: {error}", dir.display());
}

/// Takes the owner's write bit from the mode a create asks for, through the process's mask, and establishes
/// that the mask narrows a create in `dir`. A directory's default ACL sets each new entry's mode in the mask's
/// place, and a scratch directory inherits one from the base it is made under, so the default ACL of `dir` is
/// removed first ([`remove_default_acl`]). A file then created in `dir` at mode 0600, with no change of mode
/// behind its create, must read mode 0400. Returns the earlier mask. The caller runs in a child of its own,
/// since the mask is the whole process's.
///
/// # Panics
///
/// If `dir` holds a NUL byte, if the removal of the default ACL fails otherwise than by finding none
/// (`ENODATA`, or `ENOTSUP` on a file system with no ACLs), or if the file created under the mask does not
/// read mode 0400.
pub(crate) fn narrowing_mask(dir: &std::path::Path) -> libc::mode_t {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    remove_default_acl(dir);
    // SAFETY: `umask` reads no memory, and the child runs this one test, so no other test sees the changed mask.
    let earlier = unsafe { libc::umask(0o200) };
    let probe = dir.join("unadjusted");
    let created = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&probe)
        .unwrap();
    let mode = created.metadata().unwrap().mode() & 0o7777;
    fs::remove_file(&probe).unwrap();
    assert_eq!(
        mode, 0o400,
        "a create at mode 0600 under the mask, with no change of mode behind it"
    );
    earlier
}

#[test]
fn a_written_file_reads_back_identically_and_leaves_no_temporary() {
    let dir = scratch("round-trip");
    for original in [None, Some("nvme")] {
        let mappings = sample(original);
        mappings.write(&dir.join("mappings")).unwrap();
        assert_eq!(Mappings::read(&dir.join("mappings")).unwrap(), mappings);
        assert!(!dir.join("mappings.tmp").exists());
    }
    let mut bad = sample(None);
    bad.nvme.as_mut().unwrap().bdf = "0000:00:1f.0\ninstance=i-1".into();
    assert!(
        bad.write(&dir.join("other")).is_err(),
        "a value cannot forge a field"
    );
    assert!(!dir.join("other").exists());
    let mut colon = sample(None);
    colon.wc.modules[0].file = "/lib/modules/a:b/vfio-pci.ko".into();
    assert!(
        colon.write(&dir.join("other")).is_err(),
        "a module that would not read back as itself is refused"
    );
    assert!(!dir.join("other").exists());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn malformed_files_name_the_bad_field() {
    let dir = scratch("format");
    let path = dir.join("mappings");
    let good = fs::read_to_string({
        sample(None).write(&path).unwrap();
        &path
    })
    .unwrap();
    let cases = [
        (good.replace("nvme.nsid=1\n", ""), "nvme.nsid"),
        (good.replace("nvme.nsid=1", "nvme.nsid=one"), "nvme.nsid"),
        (format!("{good}instance=i-2\n"), "instance"),
        (format!("{good}unknown=1\n"), "key"),
        (format!("{good}no separator\n"), "line"),
        (good.replace("0000:00:1f.0", "00:1f.0"), "nvme.bdf"),
        (good.replace("0000:00:1f.0", "0000:00:1F.0"), "nvme.bdf"),
        (good.replace("0000:00:1f.0", "0000:00:20.0"), "nvme.bdf"),
    ];
    for (text, field) in cases {
        fs::write(&path, text).unwrap();
        assert!(
            matches!(Mappings::read(&path), Err(MappingsError::Format(f)) if f == field),
            "{field}"
        );
    }
    fs::remove_dir_all(dir).unwrap();
}

/// A reader finds each field by its key in any line order, refuses a
/// duplicate field in a section with `Format` naming the key, and reports
/// as unknown a key unrecognized by its prefix-selected section or the head.
#[test]
fn fields_read_in_any_order_and_repeats_or_unknown_keys_of_every_section_are_refused() {
    let dir = scratch("order");
    let path = dir.join("mappings");
    let mut owner = sample(Some("nvme"));
    owner.eni = Some(eni(2));
    owner.write(&path).unwrap();
    let good = fs::read_to_string(&path).unwrap();
    let reversed: String = good.lines().rev().map(|line| format!("{line}\n")).collect();
    fs::write(&path, reversed).unwrap();
    assert_eq!(Mappings::read(&path).unwrap(), owner);
    for line in good.lines() {
        let (key, _) = line.split_once('=').unwrap();
        fs::write(&path, format!("{good}{line}\n")).unwrap();
        assert!(
            matches!(Mappings::read(&path), Err(MappingsError::Format(f)) if f == key),
            "{key}"
        );
    }
    for unknown in ["nvme.unknown=1", "eni.unknown=1", "wc.unknown=1"] {
        fs::write(&path, format!("{good}{unknown}\n")).unwrap();
        assert!(
            matches!(Mappings::read(&path), Err(MappingsError::Format("key"))),
            "{unknown}"
        );
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_file_from_another_instance_or_boot_is_stale() {
    let mappings = sample(None);
    assert!(
        mappings
            .check_current(
                "i-0123456789abcdef0",
                "6f2a9a1c-0000-4000-8000-000000000001"
            )
            .is_ok()
    );
    assert!(matches!(
        mappings.check_current("i-0fffffffffffffff0", &mappings.boot),
        Err(MappingsError::Instance)
    ));
    assert!(matches!(
        mappings.check_current(&mappings.instance, "another-boot"),
        Err(MappingsError::Boot)
    ));
}

/// A refusal is an error that reads as one sentence about the file and names no path: its caller writes the path ahead of it. A `Format` names what the reader found wrong as the reader names it, also for a well-formed value the read refuses; an `Io` of kind `InvalidData` that carries no cause reads by the four states the read refuses under that kind; an `OtherVersion` names both formats and says what follows for a hosted client's start that met the record; a `Boot` says that two texts differ.
///
/// The case rejects a text that prints a variant's name, one that reads a file of another boot as one of another instance or as written during another boot, one that says of a refused well-formed value only that its field is malformed, one that prints an `InvalidData` as an error of the operating system, and one that names a record's other format and leaves out that no release and no bind follows on this boot.
#[test]
fn a_refusal_reads_as_one_sentence_about_the_file() {
    let unread = std::io::Error::from_raw_os_error(libc::ENOENT);
    // A group MAC is well formed, and the read refuses it: the refusal is the read's own, of the encoder's text of a client's record with that one line replaced.
    let _live = Live::enter();
    let dir = scratch("one-sentence");
    let path = dir.join("mappings");
    let (_, client) = &layouts()[0];
    client.write(&path).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    let group = replaced_once(
        &text,
        "eni.mac=0a:11:22:33:44:55\n",
        "eni.mac=01:00:5e:90:10:01\n",
    );
    fs::write(&path, group).unwrap();
    let refused_value = Mappings::read(&path).expect_err("a group MAC names no one station");
    fs::remove_dir_all(dir).unwrap();
    let rows = [
        (
            format!("the file cannot be read: {unread}"),
            MappingsError::Io(unread),
        ),
        (
            "the file is no regular file, is longer than a mappings file may be, was read short of its first length, or holds bytes that are no UTF-8".to_owned(),
            MappingsError::Io(std::io::ErrorKind::InvalidData.into()),
        ),
        (
            "the file's `eni.mtu` is missing, repeated, unknown or malformed, or holds a value this read refuses".to_owned(),
            MappingsError::Format("eni.mtu"),
        ),
        (
            "the file's `eni.mac` is missing, repeated, unknown or malformed, or holds a value this read refuses".to_owned(),
            refused_value,
        ),
        (
            "the file holds no line of a format this build reads".to_owned(),
            MappingsError::Version,
        ),
        (
            "the file holds mappings format 3 in its format= line, and this build reads formats 4 to 5 and writes format 5; this start counts as a hosted client's start on this boot, so no release and no bind of this host follows on this boot: run no reset, take no other state directory, withhold the host and escalate with this output to the owner of the host's bindings; step 9 of RB-wave states the crossing, in which the build that wrote the record releases it".to_owned(),
            MappingsError::OtherVersion {
                record: 3,
                build: 5,
            },
        ),
        (
            "the file was written on another instance".to_owned(),
            MappingsError::Instance,
        ),
        (
            "the boot identity the record names differs from the one this host reads now"
                .to_owned(),
            MappingsError::Boot,
        ),
    ];
    for (sentence, refusal) in rows {
        let handed: Box<dyn std::error::Error> = Box::new(refusal);
        assert_eq!(handed.to_string(), sentence);
    }
}

#[test]
fn volume_ids_map_to_their_controller_serial() {
    assert_eq!(serial_of("vol-0abc").as_deref(), Some("vol0abc"));
    assert_eq!(serial_of("vol0abc").as_deref(), Some("vol0abc"));
    for bad in ["", "vol-", "vol-xyz", "VOL-0123"] {
        assert_eq!(serial_of(bad), None, "{bad:?}");
    }
}

#[test]
fn the_owner_lock_admits_one_holder_at_a_time() {
    let _live = Live::enter();
    let dir = scratch("lock");
    let held = OwnerLock::acquire(&dir).unwrap();
    assert_eq!(
        OwnerLock::acquire(&dir).unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    drop(held);
    assert!(super::fixture::acquired_once_free(&dir).is_ok());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_owner_lock_of_an_empty_path_locks_the_current_directory() {
    // `Path::parent` of a bare `mappings` name is the empty path, which names
    // the current directory as the state directory.
    in_own_working_directory(|| {
        let _live = Live::enter();
        let dir = scratch("empty-lock");
        sample(None).write(&dir.join("mappings")).unwrap();
        std::env::set_current_dir(&dir).unwrap();
        let held = OwnerLock::acquire(std::path::Path::new("mappings").parent().unwrap()).unwrap();
        assert_eq!(held.mappings().unwrap(), sample(None));
        assert_eq!(
            OwnerLock::acquire(&dir).unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        drop(held);
        fs::remove_dir_all(dir).unwrap();
    });
}

#[test]
fn a_bare_file_name_syncs_the_current_directory() {
    in_own_working_directory(|| {
        let dir = scratch("bare-name");
        std::env::set_current_dir(&dir).unwrap();
        sample(None)
            .write(std::path::Path::new("mappings"))
            .unwrap();
        assert_eq!(Mappings::read(&dir.join("mappings")).unwrap(), sample(None));
        fs::remove_dir_all(dir).unwrap();
    });
}

/// Each writer refuses a name ending in the suffix, in any ASCII case, with `InvalidInput` ahead of its first step.
#[test]
fn a_record_name_ending_in_the_staging_suffix_is_refused_ahead_of_every_step() {
    use super::held_directory::HeldDirectory;
    use super::record_step::{SCRIPT, Script};
    use std::ffi::OsStr;
    use std::io::ErrorKind;
    use std::os::unix::fs::MetadataExt;
    use std::path::Path;
    type Writer = fn(&Path, &str) -> std::io::Result<()>;
    let writers: [(&str, Writer); 3] = [
        ("write", |dir, name| sample(None).write(&dir.join(name))),
        ("write_kept", |dir, name| {
            Mappings::write_kept(&dir.join(name), b"written").map(drop)
        }),
        ("write_bytes_in", |dir, name| {
            let held = HeldDirectory::open(dir)?;
            Mappings::write_bytes_in(&held, OsStr::new(name), b"written")
        }),
    ];
    let kept = |entry: &Path| {
        let inode = fs::symlink_metadata(entry).ok().map(|meta| meta.ino());
        (fs::read_to_string(entry).ok(), inode)
    };
    let mut seen = Vec::new();
    let mut expected = Vec::new();
    for (writer, write) in writers {
        for name in [
            "backup.tmp",
            "backup.TMP",
            "backup.tMp",
            "backup.tmp.tmp",
            ".tmp",
            "backup.t\u{ad}mp",
            "backup.tmp\u{200b}",
            "backup\u{e9}.TMP",
            "backup.tmp.",
            "backup.TMP..",
        ] {
            let dir = scratch("staging-name");
            let entries = [dir.join(name), dir.join(format!("{name}.tmp"))];
            for entry in &entries {
                fs::write(entry, b"kept").unwrap();
            }
            let before = entries.each_ref().map(|entry| kept(entry));
            SCRIPT.set(Some(Script {
                outcomes: Vec::new(),
                reached: Vec::new(),
                observe: Box::new(|_| {}),
            }));
            let written = write(&dir, name);
            let reached = SCRIPT.take().unwrap().reached.len();
            let after = entries.each_ref().map(|entry| kept(entry));
            fs::remove_dir_all(&dir).unwrap();
            let named = written.as_ref().err().is_some_and(|error| {
                let text = error.to_string();
                text.contains(&format!("{name:?}")) && text.contains("\".tmp\"")
            });
            let kind = written.map_err(|error| error.kind());
            seen.push((writer, name, kind, named, reached, after));
            expected.push((writer, name, Err(ErrorKind::InvalidInput), true, 0, before));
        }
    }
    assert_eq!(
        seen, expected,
        "(the writer, the name, the write, the error names the name and the suffix, the steps reached, (the \
         text, the inode) of the entries at the name and at its staging name)"
    );

    fn undeviced() -> Mappings {
        Mappings {
            nvme: None,
            ..sample(None)
        }
    }
    fn counted(dir: &Path) -> usize {
        let entries: Result<Vec<_>, _> = fs::read_dir(dir).unwrap().collect();
        entries.unwrap().len()
    }
    let encoders: [(&str, Writer); 2] = [
        ("write", |dir, name| undeviced().write(&dir.join(name))),
        ("write_in", |dir, name| {
            undeviced().write_in(&HeldDirectory::open(dir)?, OsStr::new(name))
        }),
    ];
    let seen = encoders.map(|(writer, write)| {
        let dir = scratch("staging-name-unencoded");
        let refusals = ["backup.tmp", "backup"].map(|name| {
            write(&dir, name)
                .map_err(|error| (error.kind(), error.to_string().contains("\".tmp\"")))
        });
        let entries = counted(&dir);
        fs::remove_dir_all(&dir).unwrap();
        (writer, refusals, entries)
    });
    let refusals = [
        Err((ErrorKind::InvalidInput, true)),
        Err((ErrorKind::InvalidInput, false)),
    ];
    assert_eq!(
        seen,
        [("write", refusals, 0), ("write_in", refusals, 0)],
        "(the writer, a record with no device at a staging name and at a record's name: the error's kind \
         and whether it names the suffix, the directory's entries)"
    );

    let mut seen = Vec::new();
    let mut expected = Vec::new();
    for (writer, write) in writers {
        for name in [
            "backup",
            "backup.tmp.bak",
            "backup.tmpl",
            "backup.tm",
            "backuptmp",
            "tmp",
            "backup\u{e9}.tm",
            "backup.tm.",
        ] {
            let dir = scratch("record-name");
            let written = write(&dir, name).map_err(|error| error.kind());
            let entries = counted(&dir);
            let named = fs::symlink_metadata(dir.join(name)).is_ok_and(|entry| entry.is_file());
            fs::remove_dir_all(&dir).unwrap();
            seen.push((writer, name, written, entries, named));
            expected.push((writer, name, Ok(()), 1, true));
        }
    }
    assert_eq!(
        seen, expected,
        "(the writer, the name, the write, the directory's entries, a regular file answers the name)"
    );

    let dir = scratch("absent-parent");
    let absent = dir.join("absent");
    let kinds = |name: &str| {
        [
            sample(None).write(&absent.join(name)),
            Mappings::write_bytes(&absent.join(name), b"written"),
            Mappings::write_kept(&absent.join(name), b"written").map(drop),
        ]
        .map(|written| written.map_err(|error| error.kind()))
    };
    let seen = (kinds("backup.tmp"), kinds("backup"));
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!(
        seen,
        (
            [Err(ErrorKind::InvalidInput); 3],
            [Err(ErrorKind::NotFound); 3]
        ),
        "(a staging name, a record's name) under an absent parent, through write, write_bytes and write_kept"
    );
}

/// A record's displaced name is its name with `.displaced` behind it. Each writer, and the watermark log's
/// constructor, refuses a name whose ASCII bytes end in that suffix, by the match of the staging suffix: in
/// any ASCII case, with bytes outside ASCII passed over and trailing periods dropped. The refusal is
/// `InvalidInput` ahead of the first step, with a text that holds the name and the suffix, and the entries at
/// the name and at its staging name stand as they stood. No such name is a staging name: the staging reader
/// maps none, so a staging sweep lists no entry under one. A name that holds the suffix's letters short of
/// its end is a record's name and is written.
#[test]
fn a_record_name_ending_in_the_displaced_suffix_is_refused_ahead_of_every_step_and_is_no_staging_name()
 {
    use super::held_directory::HeldDirectory;
    use super::mappings::staged_record;
    use super::record_step::{SCRIPT, Script};
    use crate::storage::store::FileLog;
    use std::ffi::OsStr;
    use std::io::ErrorKind;
    use std::os::unix::fs::MetadataExt;
    use std::path::Path;
    type Writer = fn(&Path, &str) -> std::io::Result<()>;
    let writers: [(&str, Writer); 4] = [
        ("write", |dir, name| sample(None).write(&dir.join(name))),
        ("write_kept", |dir, name| {
            Mappings::write_kept(&dir.join(name), b"written").map(drop)
        }),
        ("write_bytes_in", |dir, name| {
            let held = HeldDirectory::open(dir)?;
            Mappings::write_bytes_in(&held, OsStr::new(name), b"written")
        }),
        ("FileLog::new", |dir, name| {
            FileLog::new(dir.join(name)).map(drop)
        }),
    ];
    let kept = |entry: &Path| {
        let inode = fs::symlink_metadata(entry).ok().map(|meta| meta.ino());
        (fs::read_to_string(entry).ok(), inode)
    };
    let displaced = [
        "backup.displaced",
        "backup.DISPLACED",
        "backup.diSplaced",
        "backup.tmp.displaced",
        ".displaced",
        "backup.dis\u{ad}placed",
        "backup.displaced\u{200b}",
        "backup\u{e9}.DISPLACED",
        "backup.displaced.",
        "backup.DISPLACED..",
    ];
    let mut seen = Vec::new();
    let mut expected = Vec::new();
    for (writer, write) in writers {
        for name in displaced {
            let dir = scratch("displaced-name");
            let entries = [dir.join(name), dir.join(format!("{name}.tmp"))];
            for entry in &entries {
                fs::write(entry, b"kept").unwrap();
            }
            let before = entries.each_ref().map(|entry| kept(entry));
            SCRIPT.set(Some(Script {
                outcomes: Vec::new(),
                reached: Vec::new(),
                observe: Box::new(|_| {}),
            }));
            let written = write(&dir, name);
            let reached = SCRIPT.take().unwrap().reached.len();
            let after = entries.each_ref().map(|entry| kept(entry));
            fs::remove_dir_all(&dir).unwrap();
            let named = written.as_ref().err().is_some_and(|error| {
                let text = error.to_string();
                text.contains(&format!("{name:?}")) && text.contains("\".displaced\"")
            });
            let kind = written.map_err(|error| error.kind());
            seen.push((writer, name, kind, named, reached, after));
            expected.push((writer, name, Err(ErrorKind::InvalidInput), true, 0, before));
        }
    }
    assert_eq!(
        seen, expected,
        "(the writer, the name, the write, the error names the name and the suffix, the steps reached, (the \
         text, the inode) of the entries at the name and at its staging name)"
    );
    let staged = displaced.map(|name| staged_record(name.as_bytes()).is_some());
    assert_eq!(staged, [false; 10], "no displaced name is a staging name");

    let mut seen = Vec::new();
    let mut expected = Vec::new();
    for (writer, write) in &writers[..3] {
        for name in [
            "backup.displace",
            "backup.displaced.bak",
            "backup.displacedx",
            "backupdisplaced",
            "displaced",
            "backup\u{e9}.displace",
            "backup.displace.",
        ] {
            let dir = scratch("record-name");
            let written = write(&dir, name).map_err(|error| error.kind());
            let names: Vec<_> = fs::read_dir(&dir)
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect();
            fs::remove_dir_all(&dir).unwrap();
            seen.push((*writer, name, written, names));
            expected.push((*writer, name, Ok(()), vec![name.into()]));
        }
    }
    assert_eq!(
        seen, expected,
        "(the writer, the name, the write, the directory's entries)"
    );
}

#[test]
fn a_name_that_is_no_utf8_is_matched_by_its_bytes() {
    use super::held_directory::HeldDirectory;
    use crate::storage::store::FileLog;
    use std::ffi::OsStr;
    use std::io::ErrorKind;
    use std::os::unix::ffi::OsStrExt;
    let staging = OsStr::from_bytes(b"backup.t\xffmp\xff");
    let record = OsStr::from_bytes(b"backup\xff.tm");
    let mut seen = Vec::new();
    for held in [true, false] {
        let dir = scratch("raw-name");
        let directory = HeldDirectory::open(&dir).unwrap();
        let outcomes = [staging, record].map(|name| {
            let written = match held {
                true => Mappings::write_bytes_in(&directory, name, b"written"),
                false => Mappings::write_bytes(&dir.join(name), b"written"),
            };
            written.map_err(|error| error.kind())
        });
        let names: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        fs::remove_dir_all(&dir).unwrap();
        seen.push((held, outcomes, names));
    }
    let refused_then_written = [Err(ErrorKind::InvalidInput), Ok(())];
    assert_eq!(
        seen,
        [true, false].map(|held| (held, refused_then_written, vec![record.to_owned()])),
        "(through a held directory, the writes of the staging name and of the record's name, the entries)"
    );
    let logs = [staging, record].map(|name| {
        FileLog::new(std::env::temp_dir().join(name))
            .map(drop)
            .map_err(|error| error.kind())
    });
    assert_eq!(logs, refused_then_written, "FileLog::new");
}

/// Reserving `.tmp` in every ASCII case keeps record names distinct from staging names.
#[test]
fn serial_writes_of_a_staging_name_and_of_its_record_leave_every_published_record_standing() {
    use super::held_directory::HeldDirectory;
    use std::ffi::{OsStr, OsString};
    use std::io::ErrorKind;
    let writes = [
        ("backup.tmp", "the first record"),
        ("backup", "the second record"),
    ];
    let mut lost = Vec::new();
    let mut seen = Vec::new();
    for held in [true, false] {
        let dir = scratch("staging-collision");
        let directory = HeldDirectory::open(&dir).unwrap();
        let outcomes = writes.map(|(name, text)| {
            let written = match held {
                true => Mappings::write_bytes_in(&directory, OsStr::new(name), text.as_bytes()),
                false => Mappings::write_bytes(&dir.join(name), text.as_bytes()),
            };
            (name, written.map_err(|error| error.kind()))
        });
        for ((name, text), (_, written)) in writes.iter().zip(&outcomes) {
            let standing = fs::read_to_string(dir.join(name)).ok();
            if written.is_ok() && standing.as_deref() != Some(*text) {
                lost.push((held, *name, standing));
            }
        }
        let names: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        fs::remove_dir_all(&dir).unwrap();
        seen.push((held, outcomes, names));
    }
    assert!(
        lost.is_empty(),
        "(through a held directory, the name, the text at the name) of each record whose write returned success \
         and whose text no longer stands: {lost:?}"
    );
    let refused_then_written = [
        ("backup.tmp", Err(ErrorKind::InvalidInput)),
        ("backup", Ok(())),
    ];
    assert_eq!(
        seen,
        [true, false].map(|held| (held, refused_then_written, vec![OsString::from("backup")])),
        "(through a held directory, the two writes, the directory's entries)"
    );
}

#[test]
fn a_write_whose_lookup_is_interrupted_past_its_retries_returns_eintr_with_the_names_as_they_then_stand()
 {
    use super::held_directory::{HeldDirectory, INTERRUPTED};
    use super::record_step::{RecordStep, SCRIPT, Script};
    use super::{LINKED, Unconfirmed, Unsynced};
    use std::ffi::OsStr;
    use std::io::ErrorKind;
    let (earlier, written) = ("the earlier record", "the written record");
    let rows = [
        (RecordStep::Link, 9, Some(earlier), None, RecordStep::Link),
        (
            RecordStep::Link,
            18,
            Some(earlier),
            Some(written),
            RecordStep::Link,
        ),
        (
            RecordStep::Rename,
            9,
            Some(written),
            None,
            RecordStep::DirectorySync,
        ),
    ];
    let mut seen = Vec::new();
    let mut expected = Vec::new();
    for (at, scripted, record, staging, last) in rows {
        let dir = scratch("interrupted-lookup");
        let held = HeldDirectory::open(&dir).unwrap();
        Mappings::write_bytes_in(&held, OsStr::new("record"), earlier.as_bytes()).unwrap();
        if at == RecordStep::Link {
            LINKED.set(Some(Box::new(move || INTERRUPTED.set(scripted))));
        }
        SCRIPT.set(Some(Script {
            outcomes: Vec::new(),
            reached: Vec::new(),
            observe: Box::new(move |step| {
                if step == at && step != RecordStep::Link {
                    INTERRUPTED.set(scripted);
                }
            }),
        }));
        let answer = Mappings::write_bytes_in(&held, OsStr::new("record"), written.as_bytes());
        let reached = SCRIPT.take().unwrap().reached;
        let left = INTERRUPTED.replace(0);
        let names = ["record", "record.tmp"].map(|name| fs::read_to_string(dir.join(name)).ok());
        fs::remove_dir_all(&dir).unwrap();
        let answer = answer.map_err(|error| {
            let plain = Unconfirmed::of(&error).is_none() && !Unsynced::of(&error);
            (error.kind(), error.raw_os_error(), plain)
        });
        seen.push((
            scripted,
            answer,
            names,
            left,
            reached.last().map(|step| step.0),
        ));
        let interrupted = Err((ErrorKind::Interrupted, Some(libc::EINTR), true));
        let names = [record, staging].map(|text| text.map(str::to_owned));
        expected.push((scripted, interrupted, names, 0, Some(last)));
    }
    assert_eq!(
        seen, expected,
        "(the attempts scripted to end with EINTR, the write's answer, the text at the record's name and at its \
         staging name, the scripted attempts left, the last step reached)"
    );
}

#[test]
fn the_lock_reads_the_mappings_of_its_own_directory() {
    let _live = Live::enter();
    let dir = scratch("locked-mappings");
    sample(None).write(&dir.join("mappings")).unwrap();
    let held = OwnerLock::acquire(&dir).unwrap();
    assert_eq!(held.mappings().unwrap(), sample(None));
    drop(held);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_lock_reads_the_next_hops_of_the_longest_peer_list() {
    let _live = Live::enter();
    let dir = scratch("longest-peer-list");
    let mut mappings = sample(None);
    let mut binding = eni(0);
    binding.next_hops = (0..crate::net::MAX_PEERS)
        .map(|at| {
            let octet = |place: usize| 100 + (at / place % 156) as u8;
            (
                [octet(1), octet(156), octet(156 * 156), 255].into(),
                [0xfe; 6],
            )
        })
        .collect();
    mappings.eni = Some(binding);
    mappings.write(&dir.join("mappings")).unwrap();
    assert!(fs::metadata(dir.join("mappings")).unwrap().len() > 1 << 20);
    let held = OwnerLock::acquire(&dir).unwrap();
    assert_eq!(held.mappings().unwrap(), mappings);
    drop(held);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_file_over_the_byte_bound_refuses_as_invalid_data_before_its_parse() {
    use std::io::Write;
    let dir = scratch("over-the-bound");
    let path = dir.join("mappings");
    let mut file = fs::File::create(&path).unwrap();
    file.write_all(b"format=4\n").unwrap();
    let line = b"nvme.bdf=0000:00:1f.0\n";
    let lines = usize::try_from(super::mappings::MAPPINGS_BYTES).unwrap() / line.len() + 1;
    for _ in 0..lines {
        file.write_all(line).unwrap();
    }
    drop(file);
    assert!(fs::metadata(&path).unwrap().len() > super::mappings::MAPPINGS_BYTES);
    assert!(matches!(
        Mappings::read(&path),
        Err(MappingsError::Io(error)) if error.kind() == std::io::ErrorKind::InvalidData
    ));
    fs::remove_dir_all(dir).unwrap();
}

/// The recorded MTU round-trips at 1500 and at 9001. `Mappings::read`
/// returns `Version` for a file that declares `format=3` and omits the MTU,
/// and for one that declares `format=6` and holds a key outside the
/// reader's schema.
#[test]
fn the_eni_s_mtu_round_trips_in_the_current_format_alone() {
    let dir = scratch("mtu");
    let path = dir.join("mappings");
    for mtu in [1500, 9001] {
        let mut client = sample(None);
        client.nvme = None;
        let mut binding = eni(1);
        binding.net.mtu = NonZeroU32::new(mtu).unwrap();
        client.eni = Some(binding);
        client.write(&path).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains(&format!("eni.mtu={mtu}\n")), "{text}");
        assert_eq!(Mappings::read(&path).unwrap(), client);
        let previous = text
            .replace("format=4\n", "format=3\n")
            .replace(&format!("eni.mtu={mtu}\n"), "");
        fs::write(&path, previous).unwrap();
        assert!(matches!(Mappings::read(&path), Err(MappingsError::Version)));
        let later = text.replace("format=4\n", "format=6\neni.later=1\n");
        fs::write(&path, later).unwrap();
        assert!(matches!(Mappings::read(&path), Err(MappingsError::Version)));
    }
    fs::remove_dir_all(dir).unwrap();
}

/// Every `u8` prefix in a mappings file reads as the resolver's shared
/// CIDR rule admits it: 1 through 30 read back their masked network, and
/// `/0`, `/31`, `/32` and every larger value refuse as `Format("eni.cidr")`;
/// malformed CIDR text refuses the same way.
#[test]
fn ib_cidr_admission_every_mapping_prefix_reads_under_the_shared_rule() {
    let dir = scratch("cidr");
    let path = dir.join("mappings");
    let mut mappings = sample(None);
    // `10.0.1.77` lies in `10.0.1.77/p` under every prefix, so the ENI's address stays inside each subnet a
    // row records and the read's answer turns on the CIDR alone. The record saves that address.
    let mut binding = eni(1);
    binding.eni.ipv4 = [10, 0, 1, 77].into();
    binding.net.addresses = vec!["10.0.1.77/24".into()];
    mappings.eni = Some(binding);
    mappings.write(&path).unwrap();
    let good = fs::read_to_string(&path).unwrap();
    assert!(good.contains("eni.cidr=10.0.1.0/24\n"));
    let read = |cidr: &str| {
        fs::write(
            &path,
            good.replace("eni.cidr=10.0.1.0/24\n", &format!("eni.cidr={cidr}\n")),
        )
        .unwrap();
        Mappings::read(&path).map(|mappings| mappings.eni.unwrap().eni.cidr)
    };
    for prefix in 0..=255u8 {
        let text = format!("10.0.1.77/{prefix}");
        let expected = super::eni::parse_cidr(&text).ok_or(MappingsError::Format("eni.cidr"));
        let read = read(&text);
        assert!(
            matches!((&read, &expected), (Ok(a), Ok(b)) if a == b)
                || matches!((&read, &expected), (Err(MappingsError::Format(a)), Err(MappingsError::Format(b))) if a == b),
            "/{prefix}: {read:?}"
        );
        assert_eq!(read.is_ok(), (1..=30).contains(&prefix), "/{prefix}");
    }
    assert_eq!(read("10.0.1.77/24").unwrap(), ([10, 0, 1, 0].into(), 24));
    for text in super::eni_tests::MALFORMED_CIDRS {
        assert!(
            matches!(read(text), Err(MappingsError::Format("eni.cidr"))),
            "{text:?}"
        );
    }
    fs::remove_dir_all(dir).unwrap();
}

/// The writer's own rule, stated beside its module check, is that the record
/// never holds a field it later refuses: a record `write` admits reads back
/// as itself, and any other record refuses as `InvalidInput`. The cases are
/// a PCI domain above `0xffff`, which Linux prints in five digits, a driver
/// name outside the reader's token, and a value ending in a carriage
/// return, which the reader's line split drops.
#[test]
fn a_record_the_writer_admits_reads_back_as_itself() {
    let dir = scratch("writer-admits");
    let path = dir.join("mappings");
    let mut owner = sample(None);
    owner.eni = Some(eni(1));
    let change = |edit: fn(&mut Mappings)| {
        let mut mappings = owner.clone();
        edit(&mut mappings);
        mappings
    };
    let cases = [
        ("the sample", owner.clone()),
        (
            "a controller in a five-digit domain",
            change(|m| m.nvme.as_mut().unwrap().bdf = "10000:00:1f.0".into()),
        ),
        (
            "an ENI in a five-digit domain",
            change(|m| m.eni.as_mut().unwrap().eni.bdf = "10000:00:06.0".into()),
        ),
        (
            "a driver name with a dot",
            change(|m| m.nvme.as_mut().unwrap().original_driver = "nvme.v2".into()),
        ),
        (
            "an instance ending in a carriage return",
            change(|m| m.instance.push('\r')),
        ),
    ];
    assert!(owner.write(&path).is_ok(), "the sample is admitted");
    let mut wrong = Vec::new();
    for (name, mappings) in cases {
        let _ = fs::remove_file(&path);
        match mappings.write(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::InvalidInput => {
                assert!(!path.exists(), "{name}");
            }
            written => {
                let read = Mappings::read(&path);
                if !matches!(&read, Ok(found) if *found == mappings) {
                    wrong.push(format!("{name}: write {written:?}, read {read:?}"));
                }
            }
        }
    }
    fs::remove_dir_all(dir).unwrap();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A write of a record that holds a next hop the read refuses returns `InvalidInput` and leaves the record
/// that stood at the path byte for byte: the encoder reads each record back through the read ahead of its
/// install. Each refused record is the valid one changed in its next hops: the second hop under the all-zero
/// MAC; that hop under its MAC with the group bit set; a third entry added, of the second hop's address under
/// the first peer's MAC, with both entries left as they were; and both peers moved behind the router, each
/// under the MAC it had.
#[test]
fn a_write_of_a_record_with_a_refused_next_hop_is_refused_and_the_standing_record_stays() {
    let mut owner = sample(None);
    owner.eni = Some(eni(2));
    let change = |edit: fn(&mut Vec<(std::net::Ipv4Addr, [u8; 6])>)| {
        let mut mappings = owner.clone();
        edit(&mut mappings.eni.as_mut().unwrap().next_hops);
        mappings
    };
    let refused = vec![
        ("the all-zero MAC", change(|hops| hops[1].1 = [0; 6])),
        ("a group MAC", change(|hops| hops[1].1[0] |= 1)),
        (
            "a peer address under two MACs",
            change(|hops| hops.push((hops[1].0, hops[0].1))),
        ),
        (
            "two peers behind the router under two MACs",
            change(|hops| {
                hops[0].0 = [10, 0, 2, 7].into();
                hops[1].0 = [10, 0, 3, 8].into();
            }),
        ),
    ];
    let wrong = not_refused_over(&owner, refused);
    assert!(
        wrong.is_empty(),
        "(the changed next hop, the write's answer, the standing record's bytes as they stood): {wrong:?}"
    );
}

/// The rows of `refused` that `Mappings::write` does not refuse over `control` as it must: (the row, the write's
/// answer, whether the standing record's bytes stayed) for each row whose answer is not `InvalidInput` or whose
/// write changed the standing record. Ahead of each row `control` is written afresh and read back as itself,
/// and its bytes are the standing record's, so a row's answer turns on no row before it.
fn not_refused_over(
    control: &Mappings,
    refused: Vec<(&'static str, Mappings)>,
) -> Vec<(&'static str, Result<(), std::io::ErrorKind>, bool)> {
    let dir = scratch("refused-write");
    let path = dir.join("mappings");
    let mut wrong = Vec::new();
    for (row, mappings) in refused {
        control.write(&path).unwrap();
        assert_eq!(
            Mappings::read(&path).unwrap(),
            *control,
            "the control reads back as written"
        );
        let stood = fs::read(&path).unwrap();
        let written = mappings.write(&path).map_err(|error| error.kind());
        let kept = fs::read(&path).unwrap() == stood;
        if written != Err(std::io::ErrorKind::InvalidInput) || !kept {
            wrong.push((row, written, kept));
        }
    }
    fs::remove_dir_all(dir).unwrap();
    wrong
}

/// A write of a record whose ENI address the read refuses returns `InvalidInput` and leaves the record that
/// stood at the path byte for byte, a client's and an owner's alike: the encoder reads each record back
/// through the read ahead of its install. The standing record holds `192.0.2.5` in `192.0.2.0/24`, which the
/// writer admits and the read returns as written. Each refused record differs from it in the address, the one
/// address it saves, which is that address, and its
/// subnet alone: `0.0.0.0` in `0.0.0.0/24`, `233.252.0.1` in `233.252.0.0/24`, `198.51.100.5` beside
/// `192.0.2.0/24`, `127.0.0.1` in `127.0.0.0/8`, and `255.255.255.255` in `255.255.255.0/24`.
#[test]
fn a_write_of_a_record_with_a_refused_eni_address_is_refused_and_the_standing_record_stays() {
    let mut wrong = Vec::new();
    for (layout, record) in layouts() {
        let addressed = |ipv4: [u8; 4], network: [u8; 4], prefix: u8| {
            let mut mappings = record.clone();
            let binding = mappings.eni.as_mut().unwrap();
            binding.eni.ipv4 = ipv4.into();
            binding.eni.cidr = (network.into(), prefix);
            binding.net.addresses = vec![format!("{}/{prefix}", binding.eni.ipv4)];
            mappings
        };
        let written = not_refused_over(
            &addressed([192, 0, 2, 5], [192, 0, 2, 0], 24),
            vec![
                ("0.0.0.0 in 0.0.0.0/24", addressed([0; 4], [0; 4], 24)),
                (
                    "233.252.0.1 in 233.252.0.0/24",
                    addressed([233, 252, 0, 1], [233, 252, 0, 0], 24),
                ),
                (
                    "198.51.100.5 beside 192.0.2.0/24",
                    addressed([198, 51, 100, 5], [192, 0, 2, 0], 24),
                ),
                (
                    "127.0.0.1 in 127.0.0.0/8",
                    addressed([127, 0, 0, 1], [127, 0, 0, 0], 8),
                ),
                (
                    "255.255.255.255 in 255.255.255.0/24",
                    addressed([255; 4], [255, 255, 255, 0], 24),
                ),
            ],
        );
        wrong.extend(written.into_iter().map(|row| (layout, row)));
    }
    assert!(
        wrong.is_empty(),
        "(the layout, (the address in its CIDR, the write's answer, the standing record's bytes as they stood)): {wrong:?}"
    );
}

/// A write of a record whose saved addresses lack the ENI's address returns `InvalidInput` and leaves the
/// record that stood at the path byte for byte, a client's and an owner's alike. The standing record holds
/// `10.0.1.5` and saves it. One refused record holds `10.0.1.6` beside that saved address; the other holds
/// `10.0.1.5` and saves no address.
#[test]
fn a_write_of_a_record_whose_saved_addresses_lack_the_eni_s_address_is_refused_and_the_standing_record_stays()
 {
    let mut wrong = Vec::new();
    for (layout, record) in layouts() {
        let changed = |edit: fn(&mut EniBinding)| {
            let mut mappings = record.clone();
            edit(mappings.eni.as_mut().unwrap());
            mappings
        };
        let written = not_refused_over(
            &record,
            vec![
                (
                    "the address changed beside its saved address",
                    changed(|binding| binding.eni.ipv4 = [10, 0, 1, 6].into()),
                ),
                (
                    "the saved list emptied",
                    changed(|binding| binding.net.addresses.clear()),
                ),
            ],
        );
        wrong.extend(written.into_iter().map(|row| (layout, row)));
    }
    assert!(
        wrong.is_empty(),
        "(the layout, (the row, the write's answer, the standing record's bytes as they stood)): {wrong:?}"
    );
}

/// A write of a record whose ENI MAC the read refuses returns `InvalidInput` and leaves the record that stood
/// at the path byte for byte, a client's and an owner's alike. The standing record holds the MAC
/// `00:00:5e:00:53:01`, which the writer admits and the read returns as written. Each refused record differs
/// from it in the MAC alone: all zeros, the group MAC `01:00:5e:90:10:01`, and broadcast.
#[test]
fn a_write_of_a_record_with_a_refused_eni_mac_is_refused_and_the_standing_record_stays() {
    let mut wrong = Vec::new();
    for (layout, record) in layouts() {
        let under = |mac: [u8; 6]| {
            let mut mappings = record.clone();
            mappings.eni.as_mut().unwrap().eni.mac = mac;
            mappings
        };
        let written = not_refused_over(
            &under([0x00, 0x00, 0x5e, 0x00, 0x53, 0x01]),
            vec![
                ("00:00:00:00:00:00", under([0; 6])),
                (
                    "01:00:5e:90:10:01",
                    under([0x01, 0x00, 0x5e, 0x90, 0x10, 0x01]),
                ),
                ("ff:ff:ff:ff:ff:ff", under([0xff; 6])),
            ],
        );
        wrong.extend(written.into_iter().map(|row| (layout, row)));
    }
    assert!(
        wrong.is_empty(),
        "(the layout, (the MAC, the write's answer, the standing record's bytes as they stood)): {wrong:?}"
    );
}

#[test]
fn a_staging_name_another_file_takes_behind_the_link_refuses_the_rename_and_both_files_stay() {
    use super::Unconfirmed;
    use super::mappings::LINKED;
    let dir = scratch("taken-behind-link");
    let (path, staging) = (dir.join("record"), dir.join("record.tmp"));
    Mappings::write_bytes(&path, b"the earlier record").unwrap();
    let at = staging.clone();
    LINKED.set(Some(Box::new(move || {
        fs::remove_file(&at).unwrap();
        fs::write(&at, b"another writer's file").unwrap();
    })));
    let written = Mappings::write_bytes(&path, b"the written record");
    let left = (fs::read(&path).unwrap(), fs::read(&staging).unwrap());
    fs::remove_dir_all(dir).unwrap();
    let refused = written.map_err(|error| (error.kind(), Unconfirmed::of(&error)));
    let staged = Some(Unconfirmed::Staging);
    assert_eq!(refused, Err((std::io::ErrorKind::InvalidData, staged)));
    let kept = (
        b"the earlier record".to_vec(),
        b"another writer's file".to_vec(),
    );
    assert_eq!(left, kept, "(the record, the entry at the staging name)");
}

#[test]
fn a_staging_name_replaced_ahead_of_the_install_is_refused_and_the_record_keeps_its_bytes() {
    use super::record_step::{RecordStep, SCRIPT, Script};
    type Plant = fn(&std::path::Path, &std::path::Path);
    let rows: [(&str, Plant); 2] = [
        ("another file", |staging, _| {
            fs::write(staging, b"another writer's file").unwrap();
        }),
        ("a link to another file", |staging, other| {
            std::os::unix::fs::symlink(other, staging).unwrap();
        }),
    ];
    for (row, plant) in rows {
        let dir = scratch("staging-replaced");
        let (path, staging, other) = (
            dir.join("record"),
            dir.join("record.tmp"),
            dir.join("other"),
        );
        Mappings::write_bytes(&path, b"the earlier record").unwrap();
        fs::write(&other, b"another writer's file").unwrap();
        let replace = (staging.clone(), other.clone());
        SCRIPT.set(Some(Script {
            outcomes: Vec::new(),
            reached: Vec::new(),
            observe: Box::new(move |step| {
                if step == RecordStep::Link {
                    plant(&replace.0, &replace.1);
                }
            }),
        }));
        let written = Mappings::write_bytes(&path, b"the written record");
        let reached = SCRIPT.take().unwrap().reached;
        let installed = fs::symlink_metadata(&path)
            .map(|record| record.is_file())
            .unwrap();
        let record = fs::read(&path).unwrap();
        let left = fs::read(&staging).ok();
        fs::remove_dir_all(dir).unwrap();
        assert_eq!(
            reached.last(),
            Some(&(RecordStep::Link, None)),
            "{row}: the write synced its file and reached no rename"
        );
        assert_eq!(
            written.map_err(|error| (error.kind(), error.to_string().contains("\"record.tmp\""))),
            Err((std::io::ErrorKind::AlreadyExists, true)),
            "{row}"
        );
        assert!(installed, "{row}: the record is a regular file");
        assert_eq!(record, b"the earlier record", "{row}");
        assert_eq!(
            left.as_deref(),
            Some(&b"another writer's file"[..]),
            "{row}"
        );
    }
}

/// Another entry takes the staging name behind the writer's match, as the rename is reached, and the rename
/// installs it. The writer looks at the record's name behind the rename and refuses with the cause
/// `Unconfirmed::Installed`: for a file of another inode that holds the written bytes, and for a link to the
/// written file. The directory is synced all the same, and the installed entry stands at the record's name. A
/// write whose staging name stays its own returns the handle of the installed entry.
#[test]
fn an_entry_that_takes_the_staging_name_behind_the_match_is_installed_and_the_write_refuses() {
    use super::Unconfirmed;
    use super::record_step::{RecordStep, SCRIPT, Script};
    use std::os::unix::fs::MetadataExt;
    type Plant = fn(&std::path::Path, &std::path::Path);
    let rows: [(&str, Option<Plant>); 3] = [
        ("the writer's own file", None),
        (
            "another file with the written bytes",
            Some(|staging, _| {
                fs::remove_file(staging).unwrap();
                fs::write(staging, b"the written record").unwrap();
            }),
        ),
        (
            "a link to the written file",
            Some(|staging, kept| {
                fs::rename(staging, kept).unwrap();
                std::os::unix::fs::symlink(kept, staging).unwrap();
            }),
        ),
    ];
    for (row, plant) in rows {
        let dir = scratch("staging-installed");
        let (path, staging, kept) = (dir.join("record"), dir.join("record.tmp"), dir.join("kept"));
        Mappings::write_bytes(&path, b"the earlier record").unwrap();
        let own = std::rc::Rc::new(std::cell::Cell::new(None));
        let (seen, replace) = (std::rc::Rc::clone(&own), (staging.clone(), kept.clone()));
        SCRIPT.set(Some(Script {
            outcomes: Vec::new(),
            reached: Vec::new(),
            observe: Box::new(move |step| {
                if step == RecordStep::Rename {
                    seen.set(fs::symlink_metadata(&replace.0).ok().map(|own| own.ino()));
                    if let Some(plant) = plant {
                        plant(&replace.0, &replace.1);
                    }
                }
            }),
        }));
        let written = Mappings::write_kept(&path, b"the written record");
        let reached: Vec<_> = SCRIPT
            .take()
            .unwrap()
            .reached
            .into_iter()
            .map(|step| step.0)
            .collect();
        let installed = fs::symlink_metadata(&path).unwrap();
        let bytes = fs::read(&path).unwrap();
        fs::remove_dir_all(dir).unwrap();
        assert_eq!(
            reached[reached.len() - 3..],
            [
                RecordStep::Rename,
                RecordStep::DirectoryOpen,
                RecordStep::DirectorySync
            ],
            "{row}: the directory is synced behind the rename"
        );
        assert_eq!(bytes, b"the written record", "{row}");
        let Some(written_inode) = own.get() else {
            panic!("{row}: the staging name held the writer's file as the rename was reached");
        };
        if plant.is_none() {
            let handle = written.unwrap().metadata().unwrap().ino();
            assert_eq!((installed.ino(), handle), (written_inode, written_inode));
            continue;
        }
        let error = written.unwrap_err();
        assert_eq!(
            (Unconfirmed::of(&error), error.kind()),
            (Some(Unconfirmed::Installed), std::io::ErrorKind::Other),
            "{row}"
        );
        assert_ne!(
            installed.ino(),
            written_inode,
            "{row}: the entry at the record's name is the planted one"
        );
        assert_eq!(
            installed.is_symlink(),
            row == "a link to the written file",
            "{row}"
        );
    }
}

#[test]
fn each_writer_refuses_a_foreign_entry_its_rename_installed_ahead_of_its_directory_sync_s_error() {
    use super::Unconfirmed;
    use super::held_directory::HeldDirectory;
    use super::record_step::{RecordStep, SCRIPT, Script, Scripted};
    let failed = (RecordStep::DirectorySync, Scripted::Errno(libc::EIO));
    let mut seen = Vec::new();
    let mut expected = Vec::new();
    for held in [false, true] {
        for outcomes in [Vec::new(), vec![failed]] {
            let dir = scratch("installed-sync");
            let (path, replace) = (dir.join("record"), dir.join("record.tmp"));
            Mappings::write_bytes(&path, b"the earlier record").unwrap();
            let scripted = outcomes.first().map(|outcome| outcome.1);
            SCRIPT.set(Some(Script {
                outcomes,
                reached: Vec::new(),
                observe: Box::new(move |step| {
                    if step == RecordStep::Rename {
                        fs::remove_file(&replace).unwrap();
                        fs::write(&replace, b"another writer's file").unwrap();
                    }
                }),
            }));
            let written = if held {
                let directory = HeldDirectory::open(&dir).unwrap();
                let name = std::ffi::OsStr::new("record");
                Mappings::write_bytes_in(&directory, name, b"the written record")
            } else {
                Mappings::write_kept(&path, b"the written record").map(drop)
            };
            let reached = SCRIPT.take().unwrap().reached;
            let bytes = fs::read(&path).ok();
            fs::remove_dir_all(dir).unwrap();
            let refusal = written
                .err()
                .map(|error| (Unconfirmed::of(&error), error.kind()));
            seen.push((held, refusal, reached.last().copied(), bytes));
            expected.push((
                held,
                Some((Some(Unconfirmed::Installed), std::io::ErrorKind::Other)),
                Some((RecordStep::DirectorySync, scripted)),
                Some(b"another writer's file".to_vec()),
            ));
        }
    }
    assert_eq!(
        seen, expected,
        "(the held writer, (the typed cause, the kind), the last step with its scripted outcome, the bytes at the record's name)"
    );
}

#[test]
fn a_directory_open_or_sync_that_fails_behind_the_install_gives_write_kept_the_unsynced_cause() {
    use super::Unsynced;
    use super::held_directory::HeldDirectory;
    use super::record_step::{RecordStep, SCRIPT, Script, Scripted};
    let scripted = |step| {
        SCRIPT.set(Some(Script {
            outcomes: vec![(step, Scripted::Errno(libc::ENOSPC))],
            reached: Vec::new(),
            observe: Box::new(|_| {}),
        }));
    };
    let full = std::io::Error::from_raw_os_error(libc::ENOSPC);
    let read = |error: &std::io::Error| (Unsynced::of(error), error.kind(), error.raw_os_error());
    let mut seen = Vec::new();
    let mut expected = Vec::new();
    for (step, installed) in [
        (RecordStep::Create, false),
        (RecordStep::Write, false),
        (RecordStep::FileSync, false),
        (RecordStep::Rename, false),
        (RecordStep::DirectoryOpen, true),
        (RecordStep::DirectorySync, true),
    ] {
        let dir = scratch("unsynced");
        let path = dir.join("record");
        Mappings::write_bytes(&path, b"the earlier record").unwrap();
        scripted(step);
        let written = Mappings::write_kept(&path, b"the written record").map(drop);
        let reached = SCRIPT.take().unwrap().reached;
        let bytes = fs::read(&path).unwrap();
        fs::remove_dir_all(dir).unwrap();
        let error = written.unwrap_err();
        let failed = Some(Scripted::Errno(libc::ENOSPC));
        assert_eq!(reached.last(), Some(&(step, failed)), "{step:?}");
        assert_eq!(error.to_string(), full.to_string(), "{step:?}");
        seen.push((step, read(&error), bytes));
        let (cause, bytes) = match installed {
            true => ((true, full.kind(), None), &b"the written record"[..]),
            false => (
                (false, full.kind(), Some(libc::ENOSPC)),
                &b"the earlier record"[..],
            ),
        };
        expected.push((step, cause, bytes.to_vec()));
    }
    assert_eq!(
        seen, expected,
        "(the failed step, (the unsynced cause, the kind, the errno), the bytes at the record's name)"
    );

    let dir = scratch("unsynced-held");
    let directory = HeldDirectory::open(&dir).unwrap();
    scripted(RecordStep::DirectorySync);
    let written = Mappings::write_bytes_in(&directory, "record".as_ref(), b"the written record");
    SCRIPT.take();
    let bytes = fs::read(dir.join("record")).unwrap();
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(
        (read(&written.unwrap_err()), bytes),
        (
            (false, full.kind(), Some(libc::ENOSPC)),
            b"the written record".to_vec()
        ),
        "the held writer's failed sync"
    );
}

/// A create-only write whose directory open or sync fails behind its rename carries the `Unsynced` cause in
/// both forms, by its path and in a held directory. The record's name holds the written bytes, and the cause
/// states whether the sync ran. The error keeps the kind and the text of `ENOSPC`, and its `raw_os_error()`
/// is `None`.
#[test]
fn a_directory_open_or_sync_that_fails_behind_a_create_only_write_gives_both_forms_the_unsynced_cause()
 {
    use super::Unsynced;
    use super::held_directory::HeldDirectory;
    use super::record_step::{RecordStep, Scripted, scripted_run};
    const WRITTEN: &[u8] = b"the written record";
    let full = std::io::Error::from_raw_os_error(libc::ENOSPC);
    let failed = Scripted::Errno(libc::ENOSPC);
    let mut seen = Vec::new();
    let mut expected = Vec::new();
    for (step, ran) in [
        (RecordStep::DirectoryOpen, false),
        (RecordStep::DirectorySync, true),
    ] {
        for held in [false, true] {
            let dir = scratch("create-unsynced");
            let path = dir.join("record");
            let directory = HeldDirectory::open(&dir).unwrap();
            let (created, reached) = scripted_run(
                &[(step, failed)],
                |_| {},
                || match held {
                    false => Mappings::create_bytes(&path, WRITTEN),
                    true => Mappings::create_bytes_in(&directory, "record".as_ref(), WRITTEN),
                },
            );
            let bytes = fs::read(&path).ok();
            fs::remove_dir_all(dir).unwrap();
            let error = created.unwrap_err();
            assert_eq!(
                reached.last(),
                Some(&(step, Some(failed))),
                "{step:?}, held {held}"
            );
            let cause = (Unsynced::of(&error), Unsynced::ran(&error));
            let read = (error.kind(), error.raw_os_error(), error.to_string());
            seen.push((step, held, cause, read, bytes));
            let read = (full.kind(), None, full.to_string());
            expected.push((step, held, (true, ran), read, Some(WRITTEN.to_vec())));
        }
    }
    assert_eq!(
        seen, expected,
        "(the failed step, the held form, (the unsynced cause, whether the sync ran), (the kind, the errno, the \
         text), the bytes at the record's name)"
    );
}

/// `write_kept_answered` composes the steps of `write_kept` in the same order and returns the written file
/// beside the writer's answer. Over an untroubled write, a directory sync that fails, a look behind the
/// rename that reads another file, and that look ahead of a directory sync that fails as well, the two reach
/// the same steps with the same outcomes, return the same
/// result by kind, cause, errno and text, and leave the same bytes at the record's name. The look that reads
/// another file answers ahead of the failed sync in both. Behind an error that
/// follows the rename, the file that `write_kept_answered` hands back is the one the write staged, by device
/// and inode: the entry at the record's name where the sync failed, and the file that the planted entry
/// displaced where the look read another file.
#[test]
fn the_answered_write_takes_the_steps_of_write_kept_and_hands_back_the_file_it_staged() {
    use super::record_step::{RecordStep, Scripted, scripted_run};
    use super::{Unconfirmed, Unsynced};
    use std::os::unix::fs::MetadataExt;
    type Cause = (Option<Unconfirmed>, bool);
    let identity = |meta: fs::Metadata| (meta.dev(), meta.ino());
    let read = |error: &std::io::Error| {
        let cause: Cause = (Unconfirmed::of(error), Unsynced::of(error));
        (error.kind(), cause, error.raw_os_error(), error.to_string())
    };
    // One write under a script. With `swapped`, another writer's file takes the staged file's place as the
    // rename is reached, so the rename installs that file and the writer's look behind it reads another file.
    let run = |answered: bool, outcomes: Vec<(RecordStep, Scripted)>, swapped: bool| {
        let dir = scratch("answered");
        let (path, staging) = (dir.join("record"), dir.join("record.tmp"));
        Mappings::write_bytes(&path, b"the earlier record").unwrap();
        let staged = std::rc::Rc::new(std::cell::Cell::new(None));
        let (seen, replace) = (std::rc::Rc::clone(&staged), staging.clone());
        let observe = move |step| {
            if step == RecordStep::Rename {
                seen.set(fs::symlink_metadata(&replace).ok().map(identity));
                if swapped {
                    fs::remove_file(&replace).unwrap();
                    fs::write(&replace, b"another writer's file").unwrap();
                }
            }
        };
        let ((file, answer), reached) = scripted_run(&outcomes, observe, || match answered {
            false => match Mappings::write_kept(&path, b"the written record") {
                Ok(file) => (Some(file), Ok(())),
                Err(error) => (None, Err(error)),
            },
            true => {
                match Mappings::write_kept_answered(&path, b"the written record", &mut |_| ()) {
                    Ok((file, answer)) => (Some(file), answer),
                    Err(error) => (None, Err(error)),
                }
            }
        });
        let named = fs::symlink_metadata(&path).map(identity).unwrap();
        let bytes = fs::read(&path).unwrap();
        // The record is the one entry that the write leaves in the case's own directory.
        fs::remove_file(&path).unwrap();
        fs::remove_dir(&dir).unwrap();
        let handed = file.map(|file| identity(file.metadata().unwrap()));
        let staged = staged.get().expect("the rename was reached");
        let answer = answer.map_err(|error| read(&error));
        (reached, answer, bytes, (handed, staged, named))
    };
    let full = (RecordStep::DirectorySync, Scripted::Errno(libc::ENOSPC));
    type Row = (
        &'static str,
        Vec<(RecordStep, Scripted)>,
        bool,
        Option<Cause>,
    );
    let rows: [Row; 4] = [
        ("an untroubled write", vec![], false, None),
        (
            "a directory sync that fails",
            vec![full],
            false,
            Some((None, true)),
        ),
        (
            "a look that reads another file",
            vec![],
            true,
            Some((Some(Unconfirmed::Installed), false)),
        ),
        (
            "a look that reads another file ahead of a directory sync that fails",
            vec![full],
            true,
            Some((Some(Unconfirmed::Installed), false)),
        ),
    ];
    for (row, outcomes, swapped, refusal) in rows {
        let failed = !outcomes.is_empty();
        let kept = run(false, outcomes.clone(), swapped);
        let answered = run(true, outcomes, swapped);
        assert_eq!(
            answered.0.contains(&(full.0, Some(full.1))),
            failed,
            "{row}: the scripted failure of the directory sync was reached"
        );
        assert_eq!(
            (&answered.0, &answered.1, &answered.2),
            (&kept.0, &kept.1, &kept.2),
            "{row}: (the steps reached, the result, the bytes at the record's name)"
        );
        let steps: Vec<_> = answered.0.iter().map(|reached| reached.0).collect();
        assert_eq!(
            steps,
            [
                RecordStep::Create,
                RecordStep::Write,
                RecordStep::FileSync,
                RecordStep::Link,
                RecordStep::Rename,
                RecordStep::DirectoryOpen,
                RecordStep::DirectorySync,
            ],
            "{row}: the write's steps in the writer's order"
        );
        let cause = answered.1.as_ref().err().map(|read| read.1);
        assert_eq!(cause, refusal, "{row}: the cause the answer carries");
        let (handed, staged, named) = answered.3;
        assert_eq!(handed, Some(staged), "{row}: the file handed back");
        assert_eq!(
            named == staged,
            !swapped,
            "{row}: the entry at the record's name"
        );
        let (file, _, _) = kept.3;
        assert_eq!(
            file.is_some(),
            refusal.is_none(),
            "{row}: write_kept's file"
        );
    }
}

#[test]
fn a_path_write_removes_an_empty_staging_file_of_its_user_and_refuses_naming_every_other_entry() {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    type Plant = fn(&std::path::Path);
    let empty: Plant = |at| {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true).mode(0o600);
        drop(options.open(at).unwrap());
    };
    let user = fs::metadata("/proc/thread-self").unwrap().uid();
    let other = user.checked_add(1).unwrap();
    let rows: [(&str, Plant, Option<u32>, Option<String>); 6] = [
        ("an empty file of the writer's user", empty, None, None),
        (
            "an empty file whose mode withholds reading from its user",
            |at| {
                let mut options = fs::OpenOptions::new();
                options.write(true).create_new(true).mode(0o200);
                drop(options.open(at).unwrap());
            },
            None,
            None,
        ),
        (
            "a file that holds bytes",
            |at| fs::write(at, b"a cut write").unwrap(),
            None,
            Some("a file of 11 bytes, where the write removes an empty file alone".to_owned()),
        ),
        (
            "an empty file with a second name",
            |at| {
                fs::write(at, b"").unwrap();
                fs::hard_link(at, at.with_file_name("second")).unwrap();
            },
            None,
            Some("a file of 2 names".to_owned()),
        ),
        (
            "a link",
            |at| std::os::unix::fs::symlink("record", at).unwrap(),
            None,
            Some("a symbolic link".to_owned()),
        ),
        (
            "an empty file of another user than the writer's",
            empty,
            Some(other),
            Some(format!("a file of user {user}")),
        ),
    ];
    for (case, plant, writer, kept) in rows {
        let dir = scratch("leftover");
        let (path, staging) = (dir.join("record"), dir.join("record.tmp"));
        Mappings::write_bytes(&path, b"the earlier record").unwrap();
        plant(&staging);
        let planted = fs::symlink_metadata(&staging).unwrap();
        if let Some(writer) = writer {
            super::mappings::PROCFS_USER.set(Some(("/proc/thread-self", writer)));
        }
        let written = Mappings::write_kept(&path, b"the next record").map(drop);
        super::mappings::PROCFS_USER.set(None);
        let stands = fs::symlink_metadata(&staging).ok();
        let record = fs::read(&path).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        match kept {
            None => {
                assert_eq!(written.map_err(|error| error.to_string()), Ok(()), "{case}");
                assert!(stands.is_none(), "{case}: the staging name links nothing");
                assert_eq!(record, b"the next record", "{case}");
            }
            Some(cause) => {
                let refused = written.expect_err(case);
                let named = format!(
                    "the staging name \"record.tmp\" in {} holds an entry this write did not make: {cause}; \
                     the write leaves that entry and the record as they stand",
                    dir.display()
                );
                assert_eq!(
                    (refused.kind(), refused.to_string()),
                    (std::io::ErrorKind::AlreadyExists, named),
                    "{case}"
                );
                let same = stands.is_some_and(|entry| {
                    (entry.dev(), entry.ino(), entry.len())
                        == (planted.dev(), planted.ino(), planted.len())
                });
                assert!(same, "{case}: the entry stands as planted");
                assert_eq!(record, b"the earlier record", "{case}");
            }
        }
    }
}

#[test]
fn a_path_write_leaves_the_empty_stage_of_a_write_in_progress_and_that_write_publishes() {
    use super::mappings::LINKED;
    use super::record_step::{RecordStep, SCRIPT, Script};
    use std::os::unix::fs::MetadataExt;
    use std::sync::{Arc, Mutex};
    for at_rename in [false, true] {
        let dir = scratch("live-stage");
        let path = dir.join("record");
        Mappings::write_bytes(&path, b"the earlier record").unwrap();
        let second = Arc::new(Mutex::new(None));
        let (at, answered) = (path.clone(), Arc::clone(&second));
        let contend = move || {
            let written = Mappings::write_kept(&at, b"the second writer's record").map(drop);
            let written = written.map_err(|error| (error.kind(), error.to_string()));
            *answered.lock().unwrap() = Some(written);
        };
        if at_rename {
            let mut contend = Some(contend);
            SCRIPT.set(Some(Script {
                outcomes: Vec::new(),
                reached: Vec::new(),
                observe: Box::new(move |step| {
                    if step == RecordStep::Rename
                        && let Some(contend) = contend.take()
                    {
                        std::thread::spawn(contend).join().unwrap();
                    }
                }),
            }));
        } else {
            LINKED.set(Some(Box::new(contend)));
        }
        let first = Mappings::write_kept(&path, b"");
        SCRIPT.set(None);
        let free = fs::File::open(&path).unwrap().try_lock().is_ok();
        let named = fs::metadata(&path).unwrap().ino();
        let first = first.map(|file| file.metadata().unwrap().ino() == named);
        let left = (fs::read(&path).unwrap(), dir.join("record.tmp").exists());
        fs::remove_dir_all(&dir).unwrap();
        let refused = format!(
            "the staging name \"record.tmp\" in {} holds an entry this write did not make: an empty file that \
             a write in progress holds locked; the write leaves that entry and the record as they stand",
            dir.display()
        );
        assert_eq!(
            second.lock().unwrap().clone(),
            Some(Err((std::io::ErrorKind::AlreadyExists, refused))),
            "at the rename {at_rename}: the write that met the first write's linked stage"
        );
        assert_eq!(
            first.map_err(|error| error.to_string()),
            Ok(true),
            "at the rename {at_rename}: the first write, with whether the record's name links its file"
        );
        assert_eq!(
            (left, free),
            ((Vec::new(), false), true),
            "at the rename {at_rename}: ((the record, an entry at the staging name), the returned file holds \
             no lock)"
        );
    }
}

#[test]
fn a_renewal_returns_a_file_that_holds_no_lock() {
    use super::held_directory::HeldDirectory;
    let dir = scratch("renewed-lock");
    let path = dir.join("record");
    Mappings::write_bytes(&path, b"a record").unwrap();
    let held = HeldDirectory::open(&dir).unwrap();
    let read = fs::File::open(&path).unwrap();
    let name = (std::ffi::OsStr::new("record"), super::STAGING_SUFFIX);
    let renewed = Mappings::renewed_in(&held, name, b"a record", &read);
    let free = fs::File::open(&path).unwrap().try_lock().is_ok();
    let renewed = renewed.map(drop).map_err(|error| error.to_string());
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!(
        (renewed, free),
        (Ok(()), true),
        "(the renewal, a lock request on the record's name while the renewal's file is open)"
    );
}

#[test]
fn a_path_write_refuses_a_leftover_that_gained_bytes_between_its_first_read_and_its_lock() {
    use std::io::Write;
    let dir = scratch("gained");
    let (path, staging) = (dir.join("record"), dir.join("record.tmp"));
    Mappings::write_bytes(&path, b"the earlier record").unwrap();
    fs::write(&staging, b"").unwrap();
    let at = staging.clone();
    super::mappings::SAMPLED.set(Some(Box::new(move || {
        let mut writer = fs::OpenOptions::new().write(true).open(&at).unwrap();
        writer.try_lock().unwrap();
        writer.write_all(b"a whole record").unwrap();
        writer.unlock().unwrap();
    })));
    let mut told = Vec::new();
    let written = Mappings::write_kept_answered(&path, b"the next record", &mut |line| {
        told.push(line);
    });
    let reached = super::mappings::SAMPLED.take().is_none();
    let left = (fs::read(&path).unwrap(), fs::read(&staging).ok());
    fs::remove_dir_all(&dir).unwrap();
    let refused = written
        .map(drop)
        .expect_err("a leftover with bytes refuses the write");
    let named = format!(
        "the staging name \"record.tmp\" in {} holds an entry this write did not make: a file of 14 bytes, \
         where the write removes an empty file alone; the write leaves that entry and the record as they stand",
        dir.display()
    );
    assert!(reached, "the clearing read the leftover's length");
    assert_eq!(
        (refused.kind(), refused.to_string(), told),
        (
            std::io::ErrorKind::AlreadyExists,
            named,
            Vec::<String>::new()
        ),
        "(the refusal's kind, its text, the lines told)"
    );
    assert_eq!(
        left,
        (
            b"the earlier record".to_vec(),
            Some(b"a whole record".to_vec())
        ),
        "(the record, the leftover)"
    );
}

#[test]
fn an_answered_path_write_tells_the_removal_of_an_empty_leftover_behind_its_write() {
    use std::os::unix::fs::MetadataExt;
    let dir = scratch("told");
    let (path, staging) = (dir.join("record"), dir.join("record.tmp"));
    let told = std::cell::RefCell::new(Vec::new());
    let write = |bytes: &[u8]| {
        let mut tell = |line: String| {
            let recorded = fs::read(&path).ok();
            told.borrow_mut().push((line, recorded));
        };
        let written = Mappings::write_kept_answered(&path, bytes, &mut tell);
        written.map(|(_, answer)| answer.map_err(|error| error.to_string()))
    };
    let first = write(b"the first record").map_err(|error| error.to_string());
    fs::write(&staging, b"").unwrap();
    let user = fs::metadata(&staging).unwrap().uid();
    let second = write(b"the second record").map_err(|error| error.to_string());
    fs::write(&staging, b"bytes").unwrap();
    let third = write(b"the third record").map(drop);
    let left = (fs::read(&path).unwrap(), fs::read(&staging).ok());
    fs::remove_dir_all(&dir).unwrap();
    let removed = format!(
        "removed the staging entry \"record.tmp\" in {}: a file of user {user} with one name, empty",
        dir.display()
    );
    assert_eq!(
        (first, second, third.map_err(|error| error.kind())),
        (
            Ok(Ok(())),
            Ok(Ok(())),
            Err(std::io::ErrorKind::AlreadyExists)
        ),
        "(a write with no leftover, a write over an empty leftover, a write over a leftover with bytes)"
    );
    assert_eq!(
        told.into_inner(),
        [(removed, Some(b"the second record".to_vec()))],
        "(each line told, the record's bytes when it was told)"
    );
    assert_eq!(
        left,
        (b"the second record".to_vec(), Some(b"bytes".to_vec())),
        "(the record, the leftover with bytes)"
    );
}

#[test]
fn a_path_write_that_clears_a_leftover_returns_while_standard_error_takes_no_byte() {
    crate::exact_child::run(
        "bind::mappings_tests::a_path_write_that_clears_a_leftover_returns_while_standard_error_takes_no_byte",
        std::time::Duration::from_secs(60),
        || {
            use std::io::Write;
            use std::os::fd::AsRawFd;
            use std::os::unix::fs::OpenOptionsExt;
            let dir = scratch("clear-stalled");
            let (path, staging) = (dir.join("record"), dir.join("record.tmp"));
            fs::write(&staging, b"").unwrap();
            let (reader, writer) = std::io::pipe().unwrap();
            let again = format!("/proc/self/fd/{}", writer.as_raw_fd());
            let mut filler = fs::OpenOptions::new();
            let filler = filler.write(true).custom_flags(libc::O_NONBLOCK);
            let mut filler = filler.open(again).unwrap();
            for piece in [&[b'.'; 4096][..], b"."] {
                while filler.write(piece).is_ok() {}
            }
            // SAFETY: each call takes descriptors this process holds.
            let saved = unsafe {
                let saved = libc::dup(2);
                assert!(saved > 2 && libc::dup2(writer.as_raw_fd(), 2) == 2);
                saved
            };
            let written = Mappings::write_kept(&path, b"the written record").map(drop);
            // SAFETY: `saved` is open.
            unsafe { assert_eq!((libc::dup2(saved, 2), libc::close(saved)), (2, 0)) };
            drop(reader);
            let left = (fs::read(&path).unwrap(), staging.exists());
            fs::remove_dir_all(&dir).unwrap();
            assert_eq!(written.map_err(|error| error.to_string()), Ok(()));
            assert_eq!(
                left,
                (b"the written record".to_vec(), false),
                "(the record, an entry at the staging name)"
            );
        },
    );
}

#[test]
fn a_path_write_whose_clearing_fails_returns_the_unlink_s_error_and_the_next_write_clears() {
    use super::record_step::{RecordStep, SCRIPT, Script, Scripted};
    let _live = Live::enter();
    let dir = scratch("clear-unlink");
    let (path, staging) = (dir.join("record"), dir.join("record.tmp"));
    Mappings::write_bytes(&path, b"the earlier record").unwrap();
    fs::write(&staging, b"").unwrap();
    SCRIPT.set(Some(Script {
        outcomes: vec![(RecordStep::Unlink, Scripted::Errno(libc::EACCES))],
        reached: Vec::new(),
        observe: Box::new(|_| ()),
    }));
    let failed = Mappings::write_kept(&path, b"the written record").map(drop);
    SCRIPT.take();
    let stands = (fs::read(&path).unwrap(), fs::read(&staging).ok());
    let next = Mappings::write_kept(&path, b"the written record").map(drop);
    let left = (fs::read(&path).unwrap(), staging.exists());
    fs::remove_dir_all(&dir).unwrap();
    let refused = format!(
        "the entry at the staging name \"record.tmp\" in {} could not be judged, and the write made no step: \
         Permission denied (os error 13)",
        dir.display()
    );
    assert_eq!(
        failed.map_err(|error| (error.kind(), error.to_string())),
        Err((std::io::ErrorKind::PermissionDenied, refused)),
        "the write whose clearing's unlink failed"
    );
    assert_eq!(
        stands,
        (b"the earlier record".to_vec(), Some(Vec::new())),
        "(the record, the staging entry) behind the failed write"
    );
    assert_eq!(
        (next.map_err(|error| error.to_string()), left),
        (Ok(()), (b"the written record".to_vec(), false)),
        "the next write, with (the record, an entry at the staging name) behind it"
    );
}

#[test]
fn a_failed_write_removes_the_staging_file_it_created_and_leaves_another_entry_at_that_name() {
    use super::record_step::{RecordStep, SCRIPT, Script, Scripted};
    let mut seen = Vec::new();
    for replaced in [false, true] {
        let dir = scratch("staging-cleanup");
        let (path, staging) = (dir.join("record"), dir.join("record.tmp"));
        Mappings::write_bytes(&path, b"the earlier record").unwrap();
        let at = staging.clone();
        SCRIPT.set(Some(Script {
            outcomes: vec![(RecordStep::Rename, Scripted::Errno(libc::EIO))],
            reached: Vec::new(),
            observe: Box::new(move |step| {
                if replaced && step == RecordStep::Rename {
                    fs::remove_file(&at).unwrap();
                    fs::write(&at, b"another writer's file").unwrap();
                }
            }),
        }));
        let written = Mappings::write_bytes(&path, b"the written record");
        SCRIPT.take();
        let left = (fs::read(&staging).ok(), fs::read(&path).ok());
        fs::remove_dir_all(dir).unwrap();
        seen.push((
            replaced,
            written.map_err(|error| error.raw_os_error()),
            left,
        ));
    }
    let earlier = Some(b"the earlier record".to_vec());
    assert_eq!(
        seen,
        [
            (false, Err(Some(libc::EIO)), (None, earlier.clone())),
            (
                true,
                Err(Some(libc::EIO)),
                (Some(b"another writer's file".to_vec()), earlier)
            ),
        ],
        "(the staging name replaced, the write, (the staging name's bytes, the record's bytes))"
    );
}

#[test]
fn a_read_that_ends_ahead_of_the_length_it_observed_is_refused() {
    let dir = scratch("read-shortened");
    let path = dir.join("record");
    fs::write(&path, vec![b'x'; 100]).unwrap();
    let whole = Mappings::read_bytes(&path, 4096, |_| true).map(|bytes| bytes.len());
    let shortened = Mappings::read_bytes(&path, 4096, |meta| {
        let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_len(10).unwrap();
        meta.len() == 100
    });
    let left = fs::metadata(&path).map(|meta| meta.len()).ok();
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(whole.ok(), Some(100), "the control: an unchanged file");
    assert_eq!(
        (shortened.map_err(|error| error.kind()), left),
        (Err(std::io::ErrorKind::InvalidData), Some(10))
    );
}

#[test]
fn a_read_of_an_opened_file_takes_the_file_from_offset_zero_and_refuses_a_later_offset() {
    use std::io::{Seek, SeekFrom};
    let dir = scratch("read-offset");
    let path = dir.join("record");
    fs::write(&path, b"0123456789").unwrap();
    let mut file = fs::File::open(&path).unwrap();
    let read = |file: &mut fs::File, offset: Option<u64>| {
        if let Some(offset) = offset {
            file.seek(SeekFrom::Start(offset)).unwrap();
        }
        Mappings::read_opened(file, 64, |_| true).map_err(|error| error.kind())
    };
    let seen = [
        read(&mut file, None),
        read(&mut file, None),
        read(&mut file, Some(1)),
        read(&mut file, Some(0)),
    ];
    fs::remove_dir_all(dir).unwrap();
    let whole = || Ok(b"0123456789".to_vec());
    let refused = || Err(std::io::ErrorKind::InvalidData);
    assert_eq!(
        seen,
        [whole(), refused(), refused(), whole()],
        "the read of a ten-byte file through one descriptor [as opened, behind that read with the offset at \
         the file's end, from offset 1, from offset 0 again]: a reader that took what stands behind a later \
         offset for the file would answer no bytes and then nine"
    );
}

/// The create-only write takes a record's name only where it links nothing, by its path and in a held
/// directory alike. Over an absent name it takes the steps of the replacing write and leaves the written
/// bytes closed to group and others, with no staging file. Over a name that links an entry, a file, a link or
/// a directory that stood before the call, or a file that took the name behind the writer's match as the
/// rename is reached, it refuses with the cause `Taken` at its rename: the entry stands as it stood, the
/// staging file is gone and no directory sync follows. A rename the file system refuses ends the write with
/// that error and no second rename, the name linking nothing.
#[test]
fn a_create_only_write_takes_an_absent_name_and_leaves_a_standing_entry_as_it_stood() {
    use super::Taken;
    use super::held_directory::HeldDirectory;
    use super::record_step::{Reached, RecordStep, Scripted, scripted_run};
    use std::ffi::OsString;
    use std::io;
    use std::os::unix::ffi::OsStringExt;
    use std::os::unix::fs::{MetadataExt, symlink};
    use std::path::Path;
    type Write = fn(&Path) -> io::Result<()>;
    const WRITTEN: &[u8] = b"the written record";
    const OTHER: &[u8] = b"another writer's file";
    fn held(dir: &Path) -> HeldDirectory {
        HeldDirectory::open(dir).unwrap()
    }
    // Each form with the replacing write of the same shape, whose steps it takes.
    let forms: [(&str, Write, Write); 2] = [
        (
            "by its path",
            |dir| Mappings::create_bytes(&dir.join("record"), WRITTEN),
            |dir| Mappings::write_bytes(&dir.join("record"), WRITTEN),
        ),
        (
            "in the held directory",
            |dir| Mappings::create_bytes_in(held(dir), "record".as_ref(), WRITTEN),
            |dir| Mappings::write_bytes_in(&held(dir), "record".as_ref(), WRITTEN),
        ),
    ];
    let steps =
        |reached: &Reached| -> Vec<RecordStep> { reached.iter().map(|(step, _)| *step).collect() };
    let names = |dir: &Path| -> Vec<OsString> {
        let listed = fs::read_dir(dir).unwrap();
        let mut names: Vec<OsString> = listed.map(|entry| entry.unwrap().file_name()).collect();
        names.sort();
        names
    };
    // An entry by its kind and what it holds: a file's bytes, a link's text, and nothing for a directory.
    let entry = |path: &Path| -> (&'static str, Option<Vec<u8>>) {
        let kind = fs::symlink_metadata(path).unwrap().file_type();
        match (kind.is_file(), kind.is_symlink()) {
            (true, _) => ("file", fs::read(path).ok()),
            (_, true) => {
                let text = fs::read_link(path).unwrap();
                ("link", Some(text.into_os_string().into_vec()))
            }
            _ => ("directory", None),
        }
    };
    type Plant = fn(&Path);
    // What stands under the record's name: its kind and what it holds.
    type Stands = (&'static str, Option<&'static [u8]>);
    // Each row: the entry under the record's name, whether it takes the name only as the rename is reached,
    // and what stands there behind the refused write.
    type Row = (&'static str, bool, Plant, Stands);
    let rows: [Row; 4] = [
        (
            "a file that stood",
            false,
            |record| fs::write(record, OTHER).unwrap(),
            ("file", Some(OTHER)),
        ),
        (
            "a link that stood",
            false,
            |record| symlink("nowhere", record).unwrap(),
            ("link", Some(b"nowhere".as_slice())),
        ),
        (
            "a directory that stood",
            false,
            |record| fs::create_dir(record).unwrap(),
            ("directory", None),
        ),
        (
            "a file that took the name behind the match",
            true,
            |record| fs::write(record, OTHER).unwrap(),
            ("file", Some(OTHER)),
        ),
    ];
    for (form, create, replace) in forms {
        let dir = scratch("create-absent");
        let (created, reached) = scripted_run(&[], |_| {}, || create(&dir));
        let beside = scratch("create-replacing");
        let (_, replacing) = scripted_run(&[], |_| {}, || replace(&beside));
        let record = dir.join("record");
        let mode = fs::metadata(&record).map(|record| record.mode() & 0o7777);
        let left = (fs::read(&record).ok(), names(&dir));
        fs::remove_dir_all(dir).unwrap();
        fs::remove_dir_all(beside).unwrap();
        assert_eq!(created.map_err(|error| error.kind()), Ok(()), "{form}");
        assert_eq!(mode.ok(), Some(0o600), "{form}");
        assert_eq!(
            left,
            (Some(WRITTEN.to_vec()), vec![OsString::from("record")]),
            "{form}: the written bytes and no staging file"
        );
        assert_eq!(steps(&reached), steps(&replacing), "{form}");
        assert!(steps(&reached).contains(&RecordStep::Rename), "{form}");

        for (row, late, plant, stands) in rows {
            let dir = scratch("create-taken");
            let record = dir.join("record");
            if !late {
                plant(&record);
            }
            let taken = record.clone();
            let observe = move |step| {
                if late && step == RecordStep::Rename {
                    plant(&taken);
                }
            };
            let (created, reached) = scripted_run(&[], observe, || create(&dir));
            let left = (entry(&record), names(&dir));
            fs::remove_dir_all(dir).unwrap();
            let refusal = created.err().map(|error| (Taken::of(&error), error.kind()));
            assert_eq!(
                refusal,
                Some((true, io::ErrorKind::AlreadyExists)),
                "{form}, {row}"
            );
            let stands = (stands.0, stands.1.map(<[u8]>::to_vec));
            assert_eq!(
                left,
                (stands, vec![OsString::from("record")]),
                "{form}, {row}: the entry as it stood and no staging file"
            );
            assert_eq!(
                reached.last(),
                Some(&(RecordStep::Rename, None)),
                "{form}, {row}: the write ends at its rename"
            );
        }

        let dir = scratch("create-unsupported");
        let refused = (RecordStep::Rename, Scripted::Errno(libc::EINVAL));
        let (created, reached) = scripted_run(&[refused], |_| {}, || create(&dir));
        let left = names(&dir);
        fs::remove_dir_all(dir).unwrap();
        let refusal = created
            .err()
            .map(|error| (Taken::of(&error), error.raw_os_error()));
        assert_eq!(refusal, Some((false, Some(libc::EINVAL))), "{form}");
        assert_eq!(left, Vec::<OsString>::new(), "{form}: nothing stands");
        let renames = steps(&reached);
        let renames = renames.iter().filter(|step| **step == RecordStep::Rename);
        assert_eq!(renames.count(), 1, "{form}: no second rename");
        assert_eq!(
            reached.last(),
            Some(&(refused.0, Some(refused.1))),
            "{form}"
        );
    }
}

/// The create-only write publishes a file of mode 0600 whatever the process's mask took from the staging
/// file at its creation: the form sets the staging file's mode through a descriptor of it and reads it back
/// ahead of its rename. Under a mask that takes the owner's write bit, and under one that takes the owner's
/// read bit, each form's published file reads 0600 with the written bytes and no staging file stays, while
/// a plain create at mode 0600 beside them, with no change of mode behind it, reads the mode the mask
/// left, which shows that the mask took the bit. Under a mask that removes both owner read and write
/// permissions, each form publishes a file with mode 0600. The body runs in a child of its own,
/// since the mask is the whole process's.
#[test]
fn a_create_only_write_publishes_mode_0600_under_a_mask_that_takes_an_owner_bit_at_creation() {
    crate::exact_child::run(
        "bind::mappings_tests::a_create_only_write_publishes_mode_0600_under_a_mask_that_takes_an_owner_bit_at_creation",
        std::time::Duration::from_secs(60),
        || {
            use super::held_directory::HeldDirectory;
            use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
            const WRITTEN: &[u8] = b"the written record";
            let names = |dir: &std::path::Path| -> Vec<std::ffi::OsString> {
                let listed = fs::read_dir(dir).unwrap();
                let mut names: Vec<_> = listed.map(|entry| entry.unwrap().file_name()).collect();
                names.sort();
                names
            };
            for mask in [0o200, 0o400, 0o600] {
                let dir = scratch(&format!("create-mode-{mask:o}"));
                remove_default_acl(&dir);
                let held = HeldDirectory::open(&dir).unwrap();
                // SAFETY: `umask` reads no memory, and the child runs this one test, so no other test sees
                // the changed mask.
                let earlier = unsafe { libc::umask(mask) };
                let created = [
                    Mappings::create_bytes(&dir.join("by-path"), WRITTEN),
                    Mappings::create_bytes_in(&held, "in-held".as_ref(), WRITTEN),
                ];
                let plain = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(dir.join("plain"));
                // SAFETY: as above.
                unsafe { libc::umask(earlier) };
                let mode = |name: &str| {
                    let found = fs::metadata(dir.join(name)).ok();
                    found.map(|found| format!("{:o}", found.mode() & 0o7777))
                };
                plain.expect("the plain create");
                let left = format!("{:o}", 0o600 & !mask);
                assert_eq!(
                    mode("plain"),
                    Some(left),
                    "mask {mask:o}: the mask takes its bits at a file's creation"
                );
                for (name, created) in ["by-path", "in-held"].into_iter().zip(created) {
                    created.unwrap_or_else(|refused| panic!("mask {mask:o}, {name}: {refused}"));
                    assert_eq!(
                        mode(name),
                        Some("600".to_owned()),
                        "mask {mask:o}, {name}: the published file's mode"
                    );
                    assert_eq!(fs::read(dir.join(name)).unwrap(), WRITTEN);
                }
                let left = names(&dir);
                let staged = |name: &std::ffi::OsString| name.to_string_lossy().ends_with(".tmp");
                assert!(
                    !left.iter().any(staged),
                    "mask {mask:o}: no staging file stays: {left:?}"
                );
                drop(held);
                fs::remove_dir_all(dir).unwrap();
            }
        },
    );
}

#[test]
fn a_create_only_write_links_its_staged_file_at_mode_0600_and_sets_a_mode_changed_behind_the_link_back()
 {
    crate::exact_child::run(
        "bind::mappings_tests::a_create_only_write_links_its_staged_file_at_mode_0600_and_sets_a_mode_changed_behind_the_link_back",
        std::time::Duration::from_secs(60),
        || {
            use super::held_directory::HeldDirectory;
            use super::mappings::LINKED;
            use std::os::unix::fs::{MetadataExt, PermissionsExt};
            const WRITTEN: &[u8] = b"the written record";
            let mode = |path: &std::path::Path| {
                let found = fs::symlink_metadata(path).ok();
                found.map(|found| found.mode() & 0o7777)
            };
            let rows = [
                ("by-path", false),
                ("in-held", false),
                ("by-path", true),
                ("in-held", true),
            ];
            let dirs = rows.map(|(form, _)| scratch(&format!("staged-mode-{form}")));
            let mut seen = Vec::new();
            for ((form, widened), dir) in rows.into_iter().zip(dirs) {
                narrowing_mask(&dir);
                let held = HeldDirectory::open(&dir).unwrap();
                let (record, staging) = (dir.join("record"), dir.join("record.tmp"));
                let at_link = std::rc::Rc::new(std::cell::Cell::new(None));
                let (staged, looked) = (staging.clone(), std::rc::Rc::clone(&at_link));
                LINKED.set(Some(Box::new(move || {
                    looked.set(mode(&staged));
                    if widened {
                        fs::set_permissions(&staged, fs::Permissions::from_mode(0o644)).unwrap();
                    }
                })));
                let created = match form {
                    "by-path" => Mappings::create_bytes(&record, WRITTEN),
                    _ => Mappings::create_bytes_in(&held, "record".as_ref(), WRITTEN),
                };
                created.unwrap_or_else(|refused| panic!("{form}, widened {widened}: {refused}"));
                seen.push((form, widened, at_link.get(), mode(&record), mode(&staging)));
                drop(held);
                fs::remove_dir_all(dir).unwrap();
            }
            assert_eq!(
                seen,
                [
                    ("by-path", false, Some(0o600), Some(0o600), None),
                    ("in-held", false, Some(0o600), Some(0o600), None),
                    ("by-path", true, Some(0o600), Some(0o600), None),
                    ("in-held", true, Some(0o600), Some(0o600), None),
                ],
                "(the form, a mode widened behind the link, the staged file's mode behind its link, the \
                 published file's mode, the staging name behind the write)"
            );
        },
    );
}

fn unnamed_in(dir: &std::path::Path) -> Vec<(u32, u64)> {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    let mut within = dir.as_os_str().as_bytes().to_vec();
    within.extend_from_slice(b"/#");
    let mut found = Vec::new();
    for descriptor in fs::read_dir("/proc/self/fd").unwrap() {
        let descriptor = descriptor.unwrap().path();
        let Ok(target) = fs::read_link(&descriptor) else {
            continue;
        };
        if target.as_os_str().as_bytes().starts_with(&within) {
            let file = fs::metadata(&descriptor).unwrap();
            found.push((file.mode() & 0o7777, file.len()));
        }
    }
    found
}

#[test]
fn a_private_write_holds_its_unnamed_staged_file_at_mode_0600_at_its_first_byte() {
    crate::exact_child::run(
        "bind::mappings_tests::a_private_write_holds_its_unnamed_staged_file_at_mode_0600_at_its_first_byte",
        std::time::Duration::from_secs(60),
        || {
            use super::held_directory::HeldDirectory;
            use super::record_step::{RecordStep, scripted_run};
            const WRITTEN: &[u8] = b"the written record";
            let mut seen = Vec::new();
            for form in ["create_bytes", "create_bytes_in", "write_private"] {
                let dir = scratch(&format!("first-byte-{form}"));
                let earlier = narrowing_mask(&dir);
                let held = HeldDirectory::open(&dir).unwrap();
                let record = dir.join("record");
                let at_write = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
                let (looked, within) = (std::rc::Rc::clone(&at_write), dir.clone());
                let observe = move |step: RecordStep| {
                    if step == RecordStep::Write {
                        looked.borrow_mut().push(unnamed_in(&within));
                    }
                };
                let (written, _) = scripted_run(&[], observe, || match form {
                    "create_bytes" => Mappings::create_bytes(&record, WRITTEN),
                    "create_bytes_in" => {
                        Mappings::create_bytes_in(&held, "record".as_ref(), WRITTEN)
                    }
                    _ => Mappings::write_private(&record, WRITTEN).map(drop),
                });
                // SAFETY: `umask` reads no memory, and the child runs this one test, so no other test sees the
                // changed mask.
                unsafe { libc::umask(earlier) };
                written.unwrap_or_else(|refused| panic!("{form}: {refused}"));
                let first = at_write.borrow().first().cloned();
                seen.push((form, first, fs::read(&record).unwrap() == WRITTEN));
                drop(held);
                fs::remove_dir_all(dir).unwrap();
            }
            let unwritten = Some(vec![(0o600, 0)]);
            assert_eq!(
                seen,
                [
                    ("create_bytes", unwritten.clone(), true),
                    ("create_bytes_in", unwritten.clone(), true),
                    ("write_private", unwritten, true),
                ],
                "(the form, the mode and the length of each unnamed file of the directory at the write's \
                 first byte, the record holds the written bytes)"
            );
        },
    );
}

/// The private forms of the record write set the staging file's mode on its unnamed descriptor and read it back
/// there, ahead of the write and the link. Under a mask that takes the owner's write bit from the mode the
/// create asks for, which each round establishes on its own directory (`narrowing_mask`), a change of mode
/// that returns success and changes nothing (`MODE_KEPT`) refuses
/// `write_private` and `write_kept_over` with `PermissionDenied` and no cause of the writer's: the record keeps
/// its bytes and its inode, and no staging entry stands. Under the same mask and without the seam each form
/// publishes a file of mode 0600. The body runs in a child of its own, since the mask is the whole process's.
#[test]
fn a_private_write_whose_change_of_mode_does_not_take_is_refused_with_nothing_staged() {
    crate::exact_child::run(
        "bind::mappings_tests::a_private_write_whose_change_of_mode_does_not_take_is_refused_with_nothing_staged",
        std::time::Duration::from_secs(60),
        || {
            use super::Unconfirmed;
            use super::mappings::MODE_KEPT;
            use std::os::unix::fs::{MetadataExt, PermissionsExt};
            const EARLIER: &[u8] = b"the earlier record";
            const WRITTEN: &[u8] = b"the written record";
            type Write = fn(&std::path::Path, &fs::File) -> std::io::Result<fs::File>;
            let forms: [(&str, Write); 2] = [
                ("write_private", |path, _| {
                    Mappings::write_private(path, WRITTEN)
                }),
                ("write_kept_over", |path, read| {
                    let (directory, name) = super::HeldDirectory::containing(path)?;
                    Mappings::write_kept_over(&directory, name, WRITTEN, read)
                }),
            ];
            for (form, write) in forms {
                for kept in [true, false] {
                    let dir = scratch("mode-kept");
                    let path = dir.join("record");
                    fs::write(&path, EARLIER).unwrap();
                    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
                    let read = fs::File::open(&path).unwrap();
                    let stood = read.metadata().unwrap().ino();
                    let earlier = narrowing_mask(&dir);
                    MODE_KEPT.set(kept);
                    let written = write(&path, &read);
                    // SAFETY: `umask` reads no memory, and the child runs this one test, so no other test sees
                    // the changed mask.
                    unsafe { libc::umask(earlier) };
                    assert!(
                        !MODE_KEPT.take(),
                        "{form}: the write reached its change of mode"
                    );
                    let meta = fs::metadata(&path).unwrap();
                    let left = (
                        fs::read(&path).unwrap(),
                        meta.ino() == stood,
                        format!("{:o}", meta.mode() & 0o7777),
                    );
                    let listed = fs::read_dir(&dir).unwrap();
                    let names: Vec<_> = listed.map(|entry| entry.unwrap().file_name()).collect();
                    fs::remove_dir_all(dir).unwrap();
                    let written = written
                        .map(drop)
                        .map_err(|error| (error.kind(), Unconfirmed::of(&error)));
                    let (answer, stands) = match kept {
                        true => (
                            Err((std::io::ErrorKind::PermissionDenied, None)),
                            (EARLIER.to_vec(), true, "600".to_owned()),
                        ),
                        false => (Ok(()), (WRITTEN.to_vec(), false, "600".to_owned())),
                    };
                    assert_eq!(written, answer, "{form}, the seam {kept}");
                    assert_eq!(
                        left, stands,
                        "{form}, the seam {kept}: the record's bytes, whether it is the file that stood, its mode"
                    );
                    assert_eq!(names, ["record"], "{form}, the seam {kept}: nothing staged");
                }
            }
        },
    );
}

/// The replacing write publishes a file of mode 0600 whatever the process's mask took from the staging file
/// at its creation: the shared body sets the staging file's mode through its unnamed descriptor, ahead of the
/// write and of the link. Under a mask that takes the owner's write bit, and under one that takes the owner's
/// read bit, a plain create at mode 0600 reads the mode the mask left, which shows that the mask took the bit.
/// Each replacing entry, by a path and in a held directory, stages a file that reads 0600 as its staging name
/// links it and publishes it at mode 0600, and the authority's reader of a private record returns the written
/// bytes. The body runs in a child of its own, since the mask is the whole process's.
#[test]
fn a_replacing_write_publishes_mode_0600_under_a_mask_that_takes_an_owner_bit_at_creation() {
    crate::exact_child::run(
        "bind::mappings_tests::a_replacing_write_publishes_mode_0600_under_a_mask_that_takes_an_owner_bit_at_creation",
        std::time::Duration::from_secs(60),
        || {
            use super::held_directory::HeldDirectory;
            use super::mappings::LINKED;
            use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
            const WRITTEN: &[u8] = b"the written record";
            type Write = fn(&std::path::Path, &HeldDirectory) -> std::io::Result<()>;
            let forms: [(&str, Write); 2] = [
                ("by-path", |dir, _| {
                    Mappings::write_bytes(&dir.join("by-path"), WRITTEN)
                }),
                ("in-held", |_, held| {
                    Mappings::write_bytes_in(held, "in-held".as_ref(), WRITTEN)
                }),
            ];
            let octal = |mode: u32| format!("{:o}", mode & 0o7777);
            let mut seen = Vec::new();
            let mut expected = Vec::new();
            for mask in [0o277, 0o400] {
                let dir = scratch(&format!("replace-mode-{mask:o}"));
                remove_default_acl(&dir);
                let held = HeldDirectory::open(&dir).unwrap();
                // SAFETY: `umask` reads no memory, and the child runs this one test, so no other test sees
                // the changed mask.
                let earlier = unsafe { libc::umask(mask) };
                let plain = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(dir.join("plain"))
                    .and_then(|file| file.metadata())
                    .map(|meta| octal(meta.mode()));
                let written = forms.map(|(name, write)| {
                    let staged = std::rc::Rc::new(std::cell::Cell::new(None));
                    let (at, linked) = (dir.join(format!("{name}.tmp")), staged.clone());
                    LINKED.set(Some(Box::new(move || {
                        linked.set(fs::metadata(&at).ok().map(|meta| meta.mode()));
                    })));
                    (name, write(&dir, &held), staged.take())
                });
                // SAFETY: as above.
                unsafe { libc::umask(earlier) };
                assert_eq!(
                    plain.ok(),
                    Some(octal(0o600 & !mask)),
                    "mask {mask:o}: premise: a plain create at mode 0600 takes its mode from the mask"
                );
                for (name, written, staged) in written {
                    let path = dir.join(name);
                    let published = fs::metadata(&path).ok().map(|meta| octal(meta.mode()));
                    let read = super::private_read(&path, WRITTEN.len(), super::fixture::euid());
                    seen.push((
                        (mask, name),
                        written.map_err(|error| error.kind()),
                        (staged.map(octal), published),
                        read.ok(),
                    ));
                    let private = Some("600".to_owned());
                    expected.push((
                        (mask, name),
                        Ok(()),
                        (private.clone(), private),
                        Some(WRITTEN.to_vec()),
                    ));
                }
                drop(held);
                fs::remove_dir_all(dir).unwrap();
            }
            assert_eq!(
                seen, expected,
                "((the mask, the entry), the write, (the staging file's mode as its name links it, the published \
                 file's mode), the bytes the private reader returns)"
            );
        },
    );
}

/// A write for a caller that replaces the file it read refuses `NotFound` where the record's name links another
/// file than the one read, or none, and tells a confirmed cleanup from one that failed. With no seam the
/// refusal carries `Displaced` and nothing is staged. With the cleanup's look at the staging name failing, and
/// with its unlink failing, the refusal carries `DisplacedUncleared` with the kind of that failure: the record's
/// name stands as it stood, another file with its bytes and its inode or still none, and the staging file
/// stands with the written bytes. A look or an unlink that finds no entry leaves nothing staged, so the refusal
/// stays `Displaced`; the seam returns its errno ahead of the call, so in those two rows the file that no
/// unlink reached still stands. Every other refusal that passes through the same cleanup returns as it did,
/// behind a cleanup that failed as well: a rename's error, a staging name that links another file, and the
/// create-only form's taken name.
#[test]
fn a_displaced_write_whose_cleanup_fails_says_that_its_staging_file_may_stand() {
    use super::mappings::{CLEANUP_LOOK_ERRNO, CLEANUP_UNLINK_ERRNO, LINKED};
    use super::record_step::{RecordStep, Scripted, scripted_run};
    use super::{Taken, Unconfirmed};
    use std::io::ErrorKind::{InvalidData, NotFound};
    use std::os::unix::fs::MetadataExt;
    const STOOD: &[u8] = b"another writer's record";
    const WRITTEN: &[u8] = b"the written record";
    #[derive(Debug, Clone, Copy)]
    enum Seam {
        No,
        Look(i32),
        Unlink(i32),
    }
    let set = |seam: Seam| match seam {
        Seam::No => {}
        Seam::Look(errno) => CLEANUP_LOOK_ERRNO.set(Some(errno)),
        Seam::Unlink(errno) => CLEANUP_UNLINK_ERRNO.set(Some(errno)),
    };
    let taken = || (CLEANUP_LOOK_ERRNO.take(), CLEANUP_UNLINK_ERRNO.take());
    let uncleared =
        |errno| Unconfirmed::DisplacedUncleared(std::io::Error::from_raw_os_error(errno).kind());
    // Each row: whether the record's name links a file at the write, the cleanup's call that fails, the cause
    // the refusal carries, and whether the staging file stands behind it.
    let rows = [
        (true, Seam::No, Unconfirmed::Displaced, false),
        (false, Seam::No, Unconfirmed::Displaced, false),
        (
            true,
            Seam::Look(libc::EACCES),
            uncleared(libc::EACCES),
            true,
        ),
        (
            false,
            Seam::Look(libc::EACCES),
            uncleared(libc::EACCES),
            true,
        ),
        (
            true,
            Seam::Unlink(libc::EROFS),
            uncleared(libc::EROFS),
            true,
        ),
        (
            false,
            Seam::Unlink(libc::EROFS),
            uncleared(libc::EROFS),
            true,
        ),
        (true, Seam::Look(libc::ENOENT), Unconfirmed::Displaced, true),
        (
            false,
            Seam::Unlink(libc::ENOENT),
            Unconfirmed::Displaced,
            true,
        ),
    ];
    for (named, seam, cause, staged) in rows {
        let dir = scratch("displaced-cleanup");
        let [path, staging, other] = ["record", "record.tmp", "read"].map(|name| dir.join(name));
        fs::write(&other, b"the file the caller read").unwrap();
        if named {
            fs::write(&path, STOOD).unwrap();
        }
        let stood = named.then(|| fs::metadata(&path).unwrap().ino());
        let read = fs::File::open(&other).unwrap();
        set(seam);
        let written = super::HeldDirectory::containing(&path).and_then(|(directory, name)| {
            Mappings::write_kept_over(&directory, name, WRITTEN, &read)
        });
        let unreached = taken();
        let left = (
            fs::read(&path).ok(),
            fs::metadata(&path).ok().map(|meta| meta.ino()),
            fs::read(&staging).ok(),
        );
        fs::remove_dir_all(dir).unwrap();
        let row = format!("a file at the name {named}, {seam:?}");
        assert_eq!(
            unreached,
            (None, None),
            "{row}: the cleanup reached the call"
        );
        let refused = written
            .map(drop)
            .map_err(|error| (error.kind(), Unconfirmed::of(&error)));
        assert_eq!(refused, Err((NotFound, Some(cause))), "{row}");
        let stands = (
            named.then(|| STOOD.to_vec()),
            stood,
            staged.then(|| WRITTEN.to_vec()),
        );
        assert_eq!(
            left, stands,
            "{row}: the record's bytes and its inode as they stood, and the staging file"
        );
    }

    let dir = scratch("refused-cleanup");
    let (path, staging) = (dir.join("record"), dir.join("record.tmp"));
    fs::write(&path, STOOD).unwrap();
    let cause = |error: &std::io::Error| {
        (
            error.raw_os_error(),
            Unconfirmed::of(error),
            Taken::of(error),
        )
    };
    let failed = (RecordStep::Rename, Scripted::Errno(libc::EIO));
    set(Seam::Unlink(libc::EROFS));
    let (renamed, _) = scripted_run(
        &[failed],
        |_| {},
        || Mappings::write_private(&path, WRITTEN),
    );
    assert_eq!(taken(), (None, None), "a rename's error: the unlink");
    let renamed = renamed.map(drop).map_err(|error| cause(&error));
    assert_eq!(renamed, Err((Some(libc::EIO), None, false)));
    assert_eq!(fs::read(&staging).ok().as_deref(), Some(WRITTEN));
    fs::remove_file(&staging).unwrap();

    set(Seam::Unlink(libc::EROFS));
    let created = Mappings::create_bytes(&path, WRITTEN);
    assert_eq!(taken(), (None, None), "a taken name: the unlink");
    let created = created.map_err(|error| cause(&error));
    assert_eq!(created, Err((None, None, true)));
    assert_eq!(fs::read(&staging).ok().as_deref(), Some(WRITTEN));
    fs::remove_file(&staging).unwrap();

    let at = staging.clone();
    LINKED.set(Some(Box::new(move || {
        fs::remove_file(&at).unwrap();
        fs::write(&at, b"another writer's file").unwrap();
    })));
    set(Seam::Look(libc::EACCES));
    let foreign = Mappings::write_private(&path, WRITTEN);
    assert_eq!(
        taken(),
        (None, None),
        "another file at the staging name: the look"
    );
    let foreign = foreign
        .map(drop)
        .map_err(|error| (error.kind(), cause(&error)));
    let staged = (None, Some(Unconfirmed::Staging), false);
    assert_eq!(foreign, Err((InvalidData, staged)));
    let left = (fs::read(&path).unwrap(), fs::read(&staging).unwrap());
    fs::remove_dir_all(dir).unwrap();
    let kept = (STOOD.to_vec(), b"another writer's file".to_vec());
    assert_eq!(left, kept, "(the record, the entry at the staging name)");
}

/// On vfat, `record.tmp` can resolve to a record with the short name `RECORD.TMP` or the name `record.tmp.`.
/// The case plants that record at `record.tmp`, the entry the writer's link meets on any file system.
fn aliased(other: &[u8]) -> (std::io::Result<()>, Option<Vec<u8>>, bool) {
    use super::held_directory::HeldDirectory;
    let dir = scratch("aliased");
    fs::write(dir.join("record.tmp"), other).unwrap();
    let held = HeldDirectory::open(&dir).unwrap();
    let written = Mappings::write_bytes_in(&held, "record".as_ref(), b"the written record");
    let left = (
        fs::read(dir.join("record.tmp")).ok(),
        dir.join("record").exists(),
    );
    fs::remove_dir_all(dir).unwrap();
    (written, left.0, left.1)
}

#[test]
fn a_write_whose_staging_name_is_another_record_s_short_alias_refuses_and_keeps_that_record() {
    let other = b"the record an earlier build wrote under a long name";
    let (written, left, record) = aliased(other);
    let refused =
        written.map_err(|error| (error.kind(), error.to_string().contains("\"record.tmp\"")));
    assert_eq!(refused, Err((std::io::ErrorKind::AlreadyExists, true)));
    assert_eq!((left.as_deref(), record), (Some(&other[..]), false));
}

#[test]
fn a_write_whose_staging_name_is_a_record_with_a_trailing_period_refuses_and_keeps_that_record() {
    let other = b"the record an earlier build wrote as record.tmp.";
    let (written, left, record) = aliased(other);
    let refused =
        written.map_err(|error| (error.kind(), error.to_string().contains("\"record.tmp\"")));
    assert_eq!(refused, Err((std::io::ErrorKind::AlreadyExists, true)));
    assert_eq!((left.as_deref(), record), (Some(&other[..]), false));
}

#[test]
fn a_link_that_answers_enoent_names_procfs_and_the_record_s_directory_and_keeps_the_record() {
    use super::record_step::{RecordStep, SCRIPT, Script, Scripted};
    let dir = scratch("link-enoent");
    let path = dir.join("record");
    Mappings::write_bytes(&path, b"the earlier record").unwrap();
    SCRIPT.set(Some(Script {
        outcomes: vec![(RecordStep::Link, Scripted::Errno(libc::ENOENT))],
        reached: Vec::new(),
        observe: Box::new(|_| {}),
    }));
    let written = Mappings::write_bytes(&path, b"the written record");
    SCRIPT.take();
    let left = (fs::read(&path).unwrap(), dir.join("record.tmp").exists());
    fs::remove_dir_all(dir).unwrap();
    let error = written.unwrap_err();
    let text = error.to_string();
    assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
    assert!(
        text.contains("/proc") && text.contains("directory was removed"),
        "{text}"
    );
    assert_eq!(left, (b"the earlier record".to_vec(), false));
}

/// After `EINTR` at `RecordStep::Link`, the write proceeds to rename if `record.tmp` names the write's unnamed file.
#[test]
fn a_link_whose_report_is_cut_behind_its_own_link_goes_on_and_installs_the_record() {
    use super::held_directory::HeldDirectory;
    use super::record_step::{RecordStep, SCRIPT, Script, Scripted};
    let dir = scratch("cut-link-report");
    let held = fs::canonicalize(&dir).unwrap();
    let prefix = format!("{}/#", held.display());
    SCRIPT.set(Some(Script {
        outcomes: vec![(RecordStep::Link, Scripted::Errno(libc::EINTR))],
        reached: Vec::new(),
        observe: Box::new(move |step| {
            if step != RecordStep::Link {
                return;
            }
            let own = fs::read_dir("/proc/self/fd").unwrap().find_map(|entry| {
                let link = entry.ok()?.path();
                let target = fs::read_link(&link).ok()?;
                target.to_str()?.starts_with(&prefix).then_some(link)
            });
            let file = fs::File::open(own.expect("the write's unnamed file")).unwrap();
            let directory = HeldDirectory::open(&held).unwrap();
            directory.link(&file, "record.tmp".as_ref()).unwrap();
        }),
    }));
    let written = Mappings::write_bytes(&dir.join("record"), b"the written record");
    let reached = SCRIPT.take().unwrap().reached;
    let left = (
        fs::read(dir.join("record")).ok(),
        dir.join("record.tmp").exists(),
    );
    fs::remove_dir_all(&dir).unwrap();
    written.unwrap();
    assert!(reached.contains(&(RecordStep::Rename, None)), "{reached:?}");
    assert_eq!(left, (Some(b"the written record".to_vec()), false));
}

#[test]
fn a_number_field_reads_in_its_one_decimal_spelling_and_a_value_holds_no_equals_sign() {
    const U32: (&str, &str) = ("4294967295", "4294967296");
    const U64: (&str, &str) = ("18446744073709551615", "18446744073709551616");
    let dir = scratch("one-form");
    let path = dir.join("mappings");
    let mut owner = sample(Some("nvme"));
    owner.eni = Some(eni(1));
    owner.write(&path).unwrap();
    let good = fs::read_to_string(&path).unwrap();
    let read = |text: String| {
        fs::write(&path, text).unwrap();
        Mappings::read(&path)
    };
    let number = |record: &Mappings, key: &str| {
        let (nvme, eni) = (record.nvme.as_ref().unwrap(), record.eni.as_ref().unwrap());
        match key {
            "nvme.nsid" => u64::from(nvme.nsid),
            "nvme.sector_size" => u64::from(nvme.sector_size),
            "nvme.capacity" => nvme.capacity,
            "eni.device_number" => u64::from(eni.eni.device_number),
            "eni.network_card" => u64::from(eni.eni.network_card),
            _ => u64::from(eni.net.mtu.get()),
        }
    };
    let rows = [
        ("nvme.nsid", "1", U32),
        ("nvme.sector_size", "512", U32),
        ("nvme.capacity", "68719476736", U64),
        ("eni.device_number", "1", U32),
        ("eni.network_card", "0", U32),
        ("eni.mtu", "9001", U32),
    ];
    for (key, written, (greatest, above)) in rows {
        let line = format!("{key}={written}\n");
        let with = |value: &str| read(replaced_once(&good, &line, &format!("{key}={value}\n")));
        let plus = format!("+{written}");
        let padded = format!("00{written}");
        for value in [plus.as_str(), padded.as_str(), above] {
            assert!(
                matches!(with(value), Err(MappingsError::Format(field)) if field == key),
                "{key}={value}"
            );
        }
        let taken = with(greatest).map(|record| number(&record, key));
        assert_eq!(taken.ok(), greatest.parse().ok(), "{key}={greatest}");
        let zero = with("0").map(|record| number(&record, key));
        match key {
            "eni.mtu" => assert!(
                matches!(zero, Err(MappingsError::Format("eni.mtu"))),
                "{zero:?}"
            ),
            _ => assert_eq!(zero.ok(), Some(0), "{key}=0"),
        }
    }
    for line in good.lines() {
        let (key, _) = line.split_once('=').unwrap();
        if key == "format" {
            continue;
        }
        let text = replaced_once(&good, &format!("{line}\n"), &format!("{line}=1\n"));
        assert!(
            matches!(read(text), Err(MappingsError::Format(field)) if field == key),
            "{line}=1"
        );
    }
    assert_eq!(read(good).ok(), Some(owner), "the written record");
    fs::remove_dir_all(dir).unwrap();
}

fn format_5_text(dir: &std::path::Path) -> (Mappings, String) {
    let path = dir.join("mappings");
    let mut owner = sample(None);
    owner.eni = Some(eni(1));
    owner.write(&path).unwrap();
    let written = fs::read_to_string(&path).unwrap();
    (owner, replaced_once(&written, "format=4\n", "format=5\n"))
}

#[test]
fn a_record_of_format_5_reads_as_format_4_with_the_mark_of_each_device() {
    let dir = scratch("marked");
    let path = dir.join("mappings");
    let (owner, five) = format_5_text(&dir);
    let read = |text: String| {
        fs::write(&path, text).unwrap();
        Mappings::read(&path)
    };
    let marks = |nvme: u64, eni: u64| Marks {
        nvme: Some(super::InstanceMark::of(nvme)),
        eni: Some(super::InstanceMark::of(eni)),
    };
    let marked = |nvme: u64, eni: u64| Mappings {
        marks: marks(nvme, eni),
        ..owner.clone()
    };
    let behind = read(format!("{five}nvme.mark=4711\neni.mark=4712\n"));
    assert_eq!(behind.ok(), Some(marked(4711, 4712)));
    let ahead = read(five.replacen('\n', "\neni.mark=1\nnvme.mark=18446744073709551615\n", 1));
    assert_eq!(ahead.ok(), Some(marked(u64::MAX, 1)));
    assert_ne!(marked(4711, 4712), marked(4711, 4713), "two marks differ");
    let mut client = owner.clone();
    client.nvme = None;
    client.write(&path).unwrap();
    let alone = fs::read_to_string(&path).unwrap();
    let alone = replaced_once(&alone, "format=4\n", "format=5\n");
    client.marks.eni = Some(super::InstanceMark::of(9));
    assert_eq!(read(format!("{alone}eni.mark=9\n")).ok(), Some(client));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_record_of_format_5_without_a_device_s_mark_or_with_a_malformed_one_is_refused_by_the_field() {
    let dir = scratch("unmarked");
    let path = dir.join("mappings");
    let (_, five) = format_5_text(&dir);
    let both = format!("{five}nvme.mark=4711\neni.mark=4712\n");
    let rows = [
        (five.clone(), "nvme.mark"),
        (format!("{five}eni.mark=4712\n"), "nvme.mark"),
        (format!("{five}nvme.mark=4711\n"), "eni.mark"),
        (format!("{five}nvme.mark=\neni.mark=4712\n"), "nvme.mark"),
        (
            format!("{five}nvme.mark=04711\neni.mark=4712\n"),
            "nvme.mark",
        ),
        (
            format!("{five}nvme.mark=+4711\neni.mark=4712\n"),
            "nvme.mark",
        ),
        (
            format!("{five}nvme.mark=0x1267\neni.mark=4712\n"),
            "nvme.mark",
        ),
        (format!("{five}nvme.mark=-1\neni.mark=4712\n"), "nvme.mark"),
        (
            format!("{five}nvme.mark=18446744073709551616\neni.mark=4712\n"),
            "nvme.mark",
        ),
        (
            format!("{five}nvme.mark=4711\neni.mark=4712 \n"),
            "eni.mark",
        ),
        (format!("{both}nvme.mark=4711\n"), "nvme.mark"),
        (format!("{both}eni.mark=4712\n"), "eni.mark"),
    ];
    for (text, field) in rows {
        fs::write(&path, &text).unwrap();
        let read = Mappings::read(&path);
        assert!(
            matches!(read, Err(MappingsError::Format(named)) if named == field),
            "{field}: {read:?}: {text}"
        );
    }
    let mut client = sample(None);
    client.nvme = None;
    client.eni = Some(eni(1));
    client.write(&path).unwrap();
    let alone = fs::read_to_string(&path).unwrap();
    let alone = replaced_once(&alone, "format=4\n", "format=5\n");
    fs::write(&path, format!("{alone}eni.mark=9\nnvme.mark=4711\n")).unwrap();
    let read = Mappings::read(&path);
    assert!(
        matches!(read, Err(MappingsError::Format("nvme.volume"))),
        "{read:?}"
    );
    fs::write(&path, both).unwrap();
    assert!(Mappings::read(&path).is_ok());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_writer_writes_format_5_with_the_mark_of_each_device_and_format_4_with_none() {
    let dir = scratch("mark-in-4");
    let path = dir.join("mappings");
    let mut owner = sample(None);
    owner.eni = Some(eni(1));
    owner.write(&path).unwrap();
    let four = fs::read_to_string(&path).unwrap();
    assert!(four.starts_with("format=4\n"), "{four}");
    assert!(!four.contains(".mark="), "{four}");
    for line in ["nvme.mark=4711", "eni.mark=4712"] {
        fs::write(&path, format!("{four}{line}\n")).unwrap();
        let read = Mappings::read(&path);
        assert!(
            matches!(read, Err(MappingsError::Format("key"))),
            "{line}: {read:?}"
        );
    }
    fs::write(&path, &four).unwrap();
    for marks in [
        Marks {
            nvme: Some(super::InstanceMark::of(4711)),
            eni: None,
        },
        Marks {
            nvme: None,
            eni: Some(super::InstanceMark::of(4712)),
        },
    ] {
        let marked = Mappings {
            marks,
            ..owner.clone()
        };
        let refused = marked.write(&path).map_err(|error| error.kind());
        assert_eq!(refused, Err(std::io::ErrorKind::InvalidInput), "{marks:?}");
        assert_eq!(fs::read_to_string(&path).unwrap(), four, "{marks:?}");
    }
    let mut client = owner.clone();
    client.nvme = None;
    client.marks.nvme = Some(super::InstanceMark::of(4711));
    client.marks.eni = Some(super::InstanceMark::of(4712));
    let refused = client.write(&path).map_err(|error| error.kind());
    assert_eq!(refused, Err(std::io::ErrorKind::InvalidInput));
    let both = Mappings {
        marks: Marks {
            nvme: Some(super::InstanceMark::of(4711)),
            eni: Some(super::InstanceMark::of(u64::MAX)),
        },
        ..owner.clone()
    };
    both.write(&path).unwrap();
    let five = fs::read_to_string(&path).unwrap();
    let fields = four.strip_prefix("format=4\n").unwrap();
    let (nvme, eni) = fields.split_at(fields.find("eni.id=").unwrap());
    let expected = format!("format=5\n{nvme}nvme.mark=4711\n{eni}eni.mark=18446744073709551615\n");
    assert_eq!(five, expected);
    assert_eq!(Mappings::read(&path).ok(), Some(both));
    fs::remove_dir_all(dir).unwrap();
}

/// The steps a record write of the replacing form reaches, in its order, written out: the create of the unnamed file, its write and its sync, the link at the staging name, the rename onto the record's name, and the open and the sync of the directory.
const REPLACING_STEPS: [super::record_step::RecordStep; 7] = {
    use super::record_step::RecordStep::{
        Create, DirectoryOpen, DirectorySync, FileSync, Link, Rename, Write,
    };
    [
        Create,
        Write,
        FileSync,
        Link,
        Rename,
        DirectoryOpen,
        DirectorySync,
    ]
};

/// Scripts `outcomes` for the record steps of this thread, with room made here for every step a case reaches: a write that is counted or refused under the script then grows no list of the script's.
fn scripted_with_room(
    outcomes: Vec<(super::record_step::RecordStep, super::record_step::Scripted)>,
) {
    use super::record_step::{SCRIPT, Script};
    SCRIPT.set(Some(Script {
        outcomes,
        reached: Vec::with_capacity(64),
        observe: Box::new(|_| {}),
    }));
}

/// The steps this thread's script reached, with the outcome each took, and no script behind it.
fn steps_reached() -> super::record_step::Reached {
    use super::record_step::SCRIPT;
    SCRIPT.take().expect("the case's script").reached
}

/// What `dir` holds: each entry's name, bytes, mode and count of names, in the order of the names.
fn entries(dir: &std::path::Path) -> Vec<(String, Vec<u8>, u32, u64)> {
    use std::os::unix::fs::MetadataExt;
    let listed = fs::read_dir(dir).unwrap();
    let mut entries: Vec<_> = listed
        .map(|entry| {
            let entry = entry.unwrap();
            let meta = entry.metadata().unwrap();
            let name = entry.file_name().into_string().unwrap();
            let bytes = fs::read(entry.path()).unwrap();
            (name, bytes, meta.mode() & 0o7777, meta.nlink())
        })
        .collect();
    entries.sort();
    entries
}

/// One entry named `record` that holds `bytes` at mode 0600 under its one name: what a record write leaves.
fn one_record(bytes: &[u8]) -> Vec<(String, Vec<u8>, u32, u64)> {
    vec![("record".to_owned(), bytes.to_vec(), 0o600, 1)]
}

/// The record write that asks the allocator for nothing takes the steps of the held directory's write, in their order, and leaves what that write leaves: the record's name links one file of the written bytes at mode 0600, over a record that stood as over none, and no staging entry stays. From its call to its return the thread's count of allocation calls does not move. A write that takes a part of its bytes goes on with the rest. The held directory's write is the control of both readings: it reaches the same steps and leaves the same entry, and it asks the allocator.
///
/// The case rejects a writer that copies the record's name into a staging name, that opens an entry through a copied name or that boxes a step's answer: each moves the count. It rejects a writer that leaves a step out or takes them in another order, and one that leaves its staging entry beside the record.
#[test]
fn the_unowned_write_takes_the_held_write_s_steps_and_leaves_its_record_with_nothing_asked_of_the_allocator()
 {
    use super::held_directory::HeldDirectory;
    use super::record_step::{RecordStep, Scripted};
    use crate::instrument::allocations;
    use std::ffi::OsStr;
    let steps = |reached: &super::record_step::Reached| {
        let steps = reached.iter().map(|(step, _)| *step);
        steps.collect::<Vec<_>>()
    };
    let dir = scratch("unowned");
    let directory = HeldDirectory::open(&dir).unwrap();
    let name = OsStr::new("record");

    // Over no record.
    scripted_with_room(Vec::new());
    let calls = allocations();
    let written = Mappings::write_bytes_unowned(&directory, name, b"the first record");
    let calls = allocations() - calls;
    assert!(written, "the write over no record");
    assert_eq!(calls, 0, "the allocation calls of the write over no record");
    assert_eq!(steps(&steps_reached()), REPLACING_STEPS, "over no record");
    assert_eq!(entries(&dir), one_record(b"the first record"));

    // Over a record that stands, with a write that takes five bytes first.
    scripted_with_room(vec![(RecordStep::Write, Scripted::Short(5))]);
    let calls = allocations();
    let written = Mappings::write_bytes_unowned(&directory, name, b"the second record");
    let calls = allocations() - calls;
    assert!(written, "the write over a record");
    assert_eq!(calls, 0, "the allocation calls of the write over a record");
    let mut twice = REPLACING_STEPS.to_vec();
    twice.insert(1, RecordStep::Write);
    assert_eq!(steps(&steps_reached()), twice, "a write in two parts");
    assert_eq!(entries(&dir), one_record(b"the second record"));

    // The control: the held directory's write.
    scripted_with_room(Vec::new());
    let calls = allocations();
    Mappings::write_bytes_in(&directory, name, b"the third record").unwrap();
    let calls = allocations() - calls;
    assert_eq!(
        steps(&steps_reached()),
        REPLACING_STEPS,
        "the held write's steps"
    );
    assert_eq!(entries(&dir), one_record(b"the third record"));
    assert_ne!(calls, 0, "the control: the held write asks the allocator");
    fs::remove_dir_all(dir).unwrap();
}

/// The refusals of the record write that asks the allocator for nothing, a step at a time: a full file system at the staging file's create and at the write, the file size limit at the write, a failed sync of the file, a failed link, a failed rename, and a failed open and a failed sync of the directory. Each is run over no record and over a record that stands. Each answers `false` with the thread's count of allocation calls unmoved, reaches no step behind the one that refused, and leaves a whole record or none: ahead of the rename the record's name links what it linked, the earlier record or nothing, and nothing is staged; behind the rename it links the written record. The write that follows each refusal, with nothing scripted, publishes its record and asks for nothing either. A directory that is gone takes no name: the write refuses at its create or, where the file system still gives a removed directory an unnamed file, at its link, the first step that names an entry.
///
/// The case rejects a refusal that forms a text or boxes its cause, which moves the count; a write that goes on behind a refused step; one that leaves its staging entry behind a refused rename; and one that answers for a record whose directory did not sync.
#[test]
fn each_refused_step_of_the_unowned_write_leaves_a_whole_record_or_none_and_asks_the_allocator_for_nothing()
 {
    use super::held_directory::HeldDirectory;
    use super::record_step::RecordStep::{
        Create, DirectoryOpen, DirectorySync, FileSync, Link, Rename, Write,
    };
    use super::record_step::Scripted;
    use crate::instrument::allocations;
    use std::ffi::OsStr;
    let name = OsStr::new("record");
    let rows = [
        (
            "a full file system at the staging file's create",
            (Create, libc::ENOSPC),
            false,
        ),
        (
            "a full file system at the write",
            (Write, libc::ENOSPC),
            false,
        ),
        (
            "the file size limit at the write",
            (Write, libc::EFBIG),
            false,
        ),
        ("a failed sync of the file", (FileSync, libc::EIO), false),
        ("a failed link", (Link, libc::EIO), false),
        ("a failed rename", (Rename, libc::EIO), false),
        (
            "a failed open of the directory",
            (DirectoryOpen, libc::EMFILE),
            true,
        ),
        (
            "a failed sync of the directory",
            (DirectorySync, libc::EIO),
            true,
        ),
    ];
    for earlier in [false, true] {
        for (what, (step, errno), installed) in rows {
            let what = format!("{what}, over a record: {earlier}");
            let dir = scratch("unowned-refused");
            let directory = HeldDirectory::open(&dir).unwrap();
            if earlier {
                Mappings::write_bytes_in(&directory, name, b"the earlier record").unwrap();
            }
            scripted_with_room(vec![(step, Scripted::Errno(errno))]);
            let calls = allocations();
            let written = Mappings::write_bytes_unowned(&directory, name, b"the written record");
            let calls = allocations() - calls;
            let reached = steps_reached();
            assert!(!written, "{what}: the write's answer");
            assert_eq!(calls, 0, "{what}: the refusal's allocation calls");
            assert_eq!(
                reached.last(),
                Some(&(step, Some(Scripted::Errno(errno)))),
                "{what}: no step behind the one that refused"
            );
            let stands = match (installed, earlier) {
                (true, _) => one_record(b"the written record"),
                (false, true) => one_record(b"the earlier record"),
                (false, false) => Vec::new(),
            };
            assert_eq!(entries(&dir), stands, "{what}: a whole record or none");

            scripted_with_room(Vec::new());
            let calls = allocations();
            let written = Mappings::write_bytes_unowned(&directory, name, b"the next record");
            let calls = allocations() - calls;
            assert_eq!(steps_reached().len(), REPLACING_STEPS.len(), "{what}");
            assert!(written, "{what}: the write behind the refusal");
            assert_eq!(calls, 0, "{what}: the next write's allocation calls");
            assert_eq!(entries(&dir), one_record(b"the next record"), "{what}");
            fs::remove_dir_all(dir).unwrap();
        }
    }

    let dir = scratch("unowned-gone");
    let directory = HeldDirectory::open(&dir).unwrap();
    fs::remove_dir(&dir).unwrap();
    scripted_with_room(Vec::new());
    let calls = allocations();
    let written = Mappings::write_bytes_unowned(&directory, name, b"the written record");
    let calls = allocations() - calls;
    assert!(!written, "a directory that is gone");
    assert_eq!(calls, 0, "a directory that is gone: allocation calls");
    // A removed directory takes no name. Where its file system still gives it an unnamed file, the write goes on to its link, which is the first step that names an entry.
    let named = steps_reached().into_iter().skip(3).map(|(step, _)| step);
    let named: Vec<_> = named.collect();
    assert!(
        named == [Link] || named.is_empty(),
        "a directory that is gone: no step behind the link: {named:?}"
    );
}

/// A staging name that another file holds refuses the record write that asks the allocator for nothing, and that file and the record stay as they stood: a file that stood at the staging name ahead of the write, which refuses the link, and a file that took the name between the write's link and its look at the name, which the look finds. A refused link asks the allocator for nothing.
///
/// The case rejects a write that renames whatever the staging name links onto the record's name, a cleanup that unlinks a staging entry which is not the write's own, and a refused link that forms the text of its cause.
#[test]
fn the_unowned_write_refuses_a_staging_name_another_file_holds_and_leaves_that_file_and_the_record()
{
    use super::held_directory::HeldDirectory;
    use super::mappings::LINKED;
    use crate::instrument::allocations;
    use std::ffi::OsStr;
    let name = OsStr::new("record");
    let held = |dir: &std::path::Path| {
        let entries = entries(dir).into_iter();
        entries
            .map(|(name, bytes, _, _)| (name, String::from_utf8(bytes).unwrap()))
            .collect::<Vec<_>>()
    };
    let both = [
        ("record".to_owned(), "the earlier record".to_owned()),
        ("record.tmp".to_owned(), "another file".to_owned()),
    ];
    let dir = scratch("unowned-staging");
    let directory = HeldDirectory::open(&dir).unwrap();
    Mappings::write_bytes_in(&directory, name, b"the earlier record").unwrap();
    let staging = dir.join("record.tmp");

    fs::write(&staging, "another file").unwrap();
    let calls = allocations();
    let written = Mappings::write_bytes_unowned(&directory, name, b"the written record");
    let calls = allocations() - calls;
    assert!(!written, "a staging name that is taken ahead of the write");
    assert_eq!(calls, 0, "the refused link's allocation calls");
    assert_eq!(held(&dir), both, "ahead of the write");

    fs::remove_file(&staging).unwrap();
    let taken = staging.clone();
    LINKED.set(Some(Box::new(move || {
        fs::remove_file(&taken).unwrap();
        fs::write(&taken, "another file").unwrap();
    })));
    let written = Mappings::write_bytes_unowned(&directory, name, b"the written record");
    assert!(!written, "a staging name that is taken behind the link");
    assert_eq!(held(&dir), both, "behind the link");
    fs::remove_dir_all(dir).unwrap();
}

/// The record write that asks the allocator for nothing refuses a name ahead of every step where the name is reserved for a staging entry or a displaced one, in any ASCII case, where it is no entry's name, and where its staging name passes the 255 bytes a name holds. The directory stays empty behind each. A name of 251 bytes, whose staging name holds 255, is written.
///
/// The case rejects a write that stages a file under a record's staging name, one that cuts a long name to its room, and one that reaches its create ahead of the check of its name.
#[test]
fn the_unowned_write_refuses_a_reserved_or_unusable_name_ahead_of_every_step() {
    use super::held_directory::HeldDirectory;
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let dir = scratch("unowned-names");
    let directory = HeldDirectory::open(&dir).unwrap();
    let long = "r".repeat(252);
    let names: [&[u8]; 9] = [
        b"record.tmp",
        b"record.TMP",
        b"record.displaced",
        b"",
        b".",
        b"..",
        b"a/b",
        b"a\0b",
        long.as_bytes(),
    ];
    for name in names {
        scripted_with_room(Vec::new());
        let written = Mappings::write_bytes_unowned(&directory, OsStr::from_bytes(name), b"w");
        let shown = String::from_utf8_lossy(name);
        assert!(!written, "{shown:?}: the write's answer");
        assert_eq!(steps_reached(), [], "{shown:?}: no step is reached");
        assert_eq!(entries(&dir), [], "{shown:?}: the directory");
    }
    let fits = "r".repeat(251);
    let written = Mappings::write_bytes_unowned(&directory, OsStr::new(&fits), b"written");
    assert!(written, "a name whose staging name holds 255 bytes");
    assert_eq!(entries(&dir), [(fits, b"written".to_vec(), 0o600, 1)]);
    fs::remove_dir_all(dir).unwrap();
}
