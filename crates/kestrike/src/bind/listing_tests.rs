//! The closed form of `ip`'s texts, row by row: the line of `ip -V`, the
//! JSON of a listing, a link object, an address of an address listing and
//! an entry of a neighbor listing.
//!
//! Each case holds one row of the form's table in `listing.rs` to texts in
//! it and texts outside it. The texts of a listing are written out, since
//! a text outside the form is one no writer of the tool prints; the two
//! listings named for a version are what a build of that tag of iproute2
//! printed for an ENA device, with the fixture's names in the place of the
//! host's.

use super::listing::{
    FLOOR, Neighbor, Refusal, Value, Version, addressed, admitted, arrays, device_at, links,
    neighbors, proxies,
};

/// The link listing of iproute2 6.1.0 for a host with a loopback device
/// and an ENA device with three alternative names. It prints no
/// `gso_ipv4_max_size` and no `gro_ipv4_max_size`.
const LINKS_6_1_0: &str = "[{\"ifindex\":1,\"ifname\":\"lo\",\"flags\":[\"LOOPBACK\",\"UP\",\"LOWER_UP\"],\"mtu\":65536,\"qdisc\":\"noqueue\",\"operstate\":\"UNKNOWN\",\"linkmode\":\"DEFAULT\",\"group\":\"default\",\"txqlen\":1000,\"link_type\":\"loopback\",\"address\":\"00:00:00:00:00:00\",\"broadcast\":\"00:00:00:00:00:00\",\"promiscuity\":0,\"allmulti\":0,\"min_mtu\":0,\"max_mtu\":0,\"inet6_addr_gen_mode\":\"eui64\",\"num_tx_queues\":1,\"num_rx_queues\":1,\"gso_max_size\":65536,\"gso_max_segs\":65535,\"tso_max_size\":524280,\"tso_max_segs\":65535,\"gro_max_size\":65536},{\"ifindex\":6,\"ifname\":\"ens6\",\"flags\":[\"BROADCAST\",\"MULTICAST\",\"UP\",\"LOWER_UP\"],\"mtu\":9001,\"qdisc\":\"mq\",\"operstate\":\"UP\",\"linkmode\":\"DEFAULT\",\"group\":\"default\",\"txqlen\":1000,\"link_type\":\"ether\",\"address\":\"0a:11:22:33:44:55\",\"broadcast\":\"ff:ff:ff:ff:ff:ff\",\"promiscuity\":0,\"allmulti\":0,\"min_mtu\":128,\"max_mtu\":9216,\"inet6_addr_gen_mode\":\"eui64\",\"num_tx_queues\":16,\"num_rx_queues\":16,\"gso_max_size\":65536,\"gso_max_segs\":65535,\"tso_max_size\":65536,\"tso_max_segs\":65535,\"gro_max_size\":65536,\"parentbus\":\"pci\",\"parentdev\":\"0000:00:06.0\",\"altnames\":[\"enp0s6\",\"eni-0123456789abcdef0\",\"device-number-1.0\"]}]\n";

/// The link listing of iproute2 6.10.0 for the same host: each device
/// gains the two members 6.1.0 does not print.
fn links_6_10_0() -> String {
    LINKS_6_1_0.replace(
        "\"gro_max_size\":65536",
        "\"gro_max_size\":65536,\"gso_ipv4_max_size\":65536,\"gro_ipv4_max_size\":65536",
    )
}

/// The byte at which `output`, the output of one command, leaves the
/// closed form, or `None` where it is inside it.
fn leaves(output: &str) -> Option<usize> {
    match arrays::<1>(output) {
        Ok(_) => None,
        Err(Refusal::Form { at, .. }) => Some(at),
        Err(other) => panic!("the form's check answers a place: {other:?}"),
    }
}

/// What the link at `index` of the one-command listing `output` reads as:
/// its name and alternative names, or the refusal.
fn named(output: &str, index: u32) -> Result<(String, Vec<String>), Refusal> {
    let [devices] = arrays(output)?;
    let read = links(&devices)?;
    let own = device_at(&read, index)?;
    let altnames = own.altnames.iter().map(|name| (*name).to_owned()).collect();
    Ok((own.name.to_owned(), altnames))
}

/// The operator's texts state the floor in the numbers of [`FLOOR`]: the
/// help in its three statements of it, and the tool's explanation of the
/// word `version`, read in the function that gives it and not in the
/// table of the case that pins it. A change of the constant alone fails
/// this case for each text that still states the numbers before it. The
/// help's mentions of 6.1.0 name a release and stand apart from the floor.
#[test]
fn the_help_and_the_tool_s_explanation_state_the_floor_s_numbers() {
    let Version(major, minor, patch) = FLOOR;
    let floor = format!("{major}.{minor}.{patch}");
    let joined = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let help = joined(include_str!("../../help/kestrike-bind.md"));
    for statement in [
        format!("need the `ip` of iproute2 {floor} or newer"),
        format!("so 6.10.0 stands above {floor}"),
        format!("binds an ENI only with an `ip` of {floor} or newer"),
    ] {
        assert!(help.contains(&statement), "the help lacks: {statement}");
    }
    let tool = include_str!("../bin/kestrike-bind.rs");
    let explained = tool
        .split_once("\nfn unverifiable(")
        .and_then(|(_, behind)| behind.split_once("\nfn "))
        .map(|(body, _)| joined(&body.replace("\\\n", " ")))
        .expect("premise: the tool's source holds the function that explains a refusal's word");
    let statement = format!("the host's ip is no iproute2 {floor} or newer");
    assert!(
        explained.contains(&statement),
        "the tool's explanation lacks: {statement}"
    );
}

/// The line of `ip -V` is taken in its one form, alone or with the libbpf
/// version, at or above 6.2.0 as three numbers: 10.0.0 stands above the
/// floor, where a comparison of the texts puts it below, and 6.10.0 above
/// 6.9.0. The libbpf version is one, two or three numbers: the tool
/// prints behind `libbpf` what stands behind `libbpf.so.` in the name of
/// the library file it has mapped, so a library laid under its soname
/// alone prints `libbpf 1`, and that part decides nothing of the floor. A
/// lower version is refused by its numbers, 6.1.0 and each later
/// 6.1 among them, alone and with the libbpf version, and every other text
/// by its form: the form of iproute2 before its releases took the
/// kernel's numbers, two numbers, four, a leading zero, a sign, a space,
/// a second line, a carriage return, no newline, and a libbpf version of
/// no number, of four, with a dot at either end or two in a row, with a
/// leading zero, a sign or a number past 32 bits, or with text behind it.
#[test]
fn the_version_line_is_taken_in_its_one_form_at_or_above_the_floor() {
    assert_eq!(FLOOR, Version(6, 2, 0));
    let taken = [
        ("ip utility, iproute2-6.2.0\n", Version(6, 2, 0)),
        (
            "ip utility, iproute2-6.10.0, libbpf 1.6.1\n",
            Version(6, 10, 0),
        ),
        (
            "ip utility, iproute2-6.9.0, libbpf 0.8.1\n",
            Version(6, 9, 0),
        ),
        ("ip utility, iproute2-6.10.0, libbpf 1\n", Version(6, 10, 0)),
        ("ip utility, iproute2-6.2.0, libbpf 1.6\n", Version(6, 2, 0)),
        ("ip utility, iproute2-6.2.0, libbpf 0\n", Version(6, 2, 0)),
        ("ip utility, iproute2-10.0.0\n", Version(10, 0, 0)),
        ("ip utility, iproute2-6.2.1\n", Version(6, 2, 1)),
    ];
    for (line, version) in taken {
        assert_eq!(admitted(line), Ok(version), "{line:?}");
    }
    assert!(Version(6, 10, 0) > Version(6, 9, 0) && Version(6, 10, 0) > FLOOR);
    let below = [
        ("ip utility, iproute2-6.1.0\n", Version(6, 1, 0)),
        (
            "ip utility, iproute2-6.1.0, libbpf 1.3.0\n",
            Version(6, 1, 0),
        ),
        ("ip utility, iproute2-6.1.1\n", Version(6, 1, 1)),
        ("ip utility, iproute2-6.1.99\n", Version(6, 1, 99)),
        ("ip utility, iproute2-6.0.0\n", Version(6, 0, 0)),
        (
            "ip utility, iproute2-6.0.9, libbpf 1.0.0\n",
            Version(6, 0, 9),
        ),
        ("ip utility, iproute2-6.1.0, libbpf 1\n", Version(6, 1, 0)),
        ("ip utility, iproute2-6.1.0, libbpf 1.3\n", Version(6, 1, 0)),
        ("ip utility, iproute2-5.19.0\n", Version(5, 19, 0)),
        ("ip utility, iproute2-5.5.0\n", Version(5, 5, 0)),
    ];
    for (line, version) in below {
        assert_eq!(admitted(line), Err(Refusal::Below(version)), "{line:?}");
    }
    let outside = [
        "",
        "\n",
        "ip utility, iproute2-ss200127\n",
        "ip utility, iproute2-6.2\n",
        "ip utility, iproute2-6.2.0.1\n",
        "ip utility, iproute2-6.02.0\n",
        "ip utility, iproute2-+6.2.0\n",
        "ip utility, iproute2-6.2.0 \n",
        "ip utility, iproute2-6.2.0",
        "ip utility, iproute2-6.2.0\r\n",
        "ip utility, iproute2-6.2.0\nip utility, iproute2-6.2.0\n",
        " ip utility, iproute2-6.2.0\n",
        "ip utility, iproute2-6.2.0, libbpf 1.6.1, extra\n",
        "ip utility, iproute2-6.2.0, libbpf 1, extra\n",
        "ip utility, iproute2-6.2.0, libbpf \n",
        "ip utility, iproute2-6.2.0, libbpf\n",
        "ip utility, iproute2-6.2.0, libbpf 1.6.1.0\n",
        "ip utility, iproute2-6.2.0, libbpf .1\n",
        "ip utility, iproute2-6.2.0, libbpf 1.\n",
        "ip utility, iproute2-6.2.0, libbpf 1..6\n",
        "ip utility, iproute2-6.2.0, libbpf 01\n",
        "ip utility, iproute2-6.2.0, libbpf 1.06\n",
        "ip utility, iproute2-6.2.0, libbpf +1\n",
        "ip utility, iproute2-6.2.0, libbpf -1\n",
        "ip utility, iproute2-6.2.0, libbpf 1 \n",
        "ip utility, iproute2-6.2.0, libbpf 4294967296\n",
        "ip utility, iproute2-6.2.0, libbpf 1.6.1\n, libbpf 1\n",
        "ip utility, iproute2-4294967296.0.0\n",
    ];
    for line in outside {
        assert_eq!(admitted(line), Err(Refusal::VersionLine), "{line:?}");
    }
}

/// A listing of iproute2 6.1.0, which the floor's release prints byte for
/// byte the same, reads as one of the release the cases ran: it holds a
/// link without the two members 6.10.0 adds,
/// which the reader does not read, and both listings give the device at
/// the index with its alternative names.
#[test]
fn a_link_listing_of_iproute2_6_1_0_reads_as_one_of_6_10_0() {
    let own = (
        "ens6".to_owned(),
        vec![
            "enp0s6".to_owned(),
            "eni-0123456789abcdef0".to_owned(),
            "device-number-1.0".to_owned(),
        ],
    );
    let newer = links_6_10_0();
    assert_ne!(newer, LINKS_6_1_0, "premise: the two listings differ");
    assert_eq!(
        [named(LINKS_6_1_0, 6), named(&newer, 6)],
        [Ok(own.clone()), Ok(own)]
    );
    assert_eq!(named(LINKS_6_1_0, 1), Ok(("lo".to_owned(), vec![])));
}

/// An output is one array for each command, each closed by one newline,
/// with nothing between the values and nothing behind the last array. A
/// missing array, a second one, text or a space behind a close, a space
/// between two values, a missing newline and an object in the place of an
/// array each leave the form where they stand.
#[test]
fn an_output_is_one_array_a_command_each_closed_by_one_newline() {
    assert_eq!(arrays::<1>("[]\n"), Ok([vec![]]));
    assert_eq!(
        arrays::<2>("[1]\n[\"a\",true,false,null]\n"),
        Ok([
            vec![Value::Number(1)],
            vec![
                Value::String("a".to_owned()),
                Value::Bool(true),
                Value::Bool(false),
                Value::Null
            ],
        ])
    );
    assert_eq!(arrays::<0>(""), Ok([]));
    let outside = [
        ("", 0),
        ("\n", 0),
        ("[]", 2),
        ("[]\n[]\n", 3),
        ("[]\n\n", 3),
        ("[]x\n", 2),
        ("[] \n", 2),
        (" []\n", 0),
        ("[ ]\n", 1),
        ("[1, 2]\n", 3),
        ("[1 ]\n", 2),
        ("[1,]\n", 3),
        ("[,1]\n", 1),
        ("[1\n", 2),
        ("{}\n", 0),
        ("[{\"a\" :1}]\n", 5),
        ("[{\"a\":1,}]\n", 8),
        ("[{a:1}]\n", 2),
        ("[tru]\n", 1),
        ("[True]\n", 1),
    ];
    for (output, at) in outside {
        assert_eq!(leaves(output), Some(at), "{output:?}");
    }
    assert!(matches!(
        arrays::<2>("[]\n"),
        Err(Refusal::Form { at: 3, .. })
    ));
}

/// A string takes the seven escapes the tool's writer prints, each read as
/// the byte it stands for, and every other byte as it stands, the bytes of
/// a character outside ASCII among them. A raw control byte, an escape
/// outside the seven (`\/` and `\u` among them, which JSON has and the
/// tool does not print) and a string with no close leave the form.
#[test]
fn a_string_takes_the_tool_s_seven_escapes_and_no_raw_control_byte() {
    let text = "[\"a\\\"b\\\\c\\bd\\fe\\nf\\rg\\th \u{2003}\u{e9}\u{7f}\"]\n";
    assert_eq!(
        arrays::<1>(text),
        Ok([vec![Value::String(
            "a\"b\\c\u{8}d\u{c}e\nf\rg\th \u{2003}\u{e9}\u{7f}".to_owned()
        )]])
    );
    let outside = [
        ("[\"a\nb\"]\n", 3),
        ("[\"a\tb\"]\n", 3),
        ("[\"a\u{1}b\"]\n", 3),
        ("[\"a\u{1b}b\"]\n", 3),
        ("[\"a\u{0}b\"]\n", 3),
        ("[\"a\\/b\"]\n", 4),
        ("[\"a\\u0041b\"]\n", 4),
        ("[\"a\\x41\"]\n", 4),
        ("[\"a\\", 4),
        ("[\"a", 3),
        ("['a']\n", 1),
    ];
    for (output, at) in outside {
        assert_eq!(leaves(output), Some(at), "{output:?}");
    }
}

/// A number is JSON's: an unsigned whole number that fits 64 bits reads as
/// its value, and a number with a minus, a fraction or an exponent, or
/// past 64 bits, as a number of another form, which a member the binder
/// does not read may hold. A leading zero, a leading plus sign, a fraction or an
/// exponent with no digit and a bare hexadecimal word leave the form.
#[test]
fn a_number_is_json_s_and_reads_as_a_value_only_unsigned_and_whole() {
    assert_eq!(
        arrays::<1>("[0,7,18446744073709551615]\n"),
        Ok([vec![
            Value::Number(0),
            Value::Number(7),
            Value::Number(u64::MAX)
        ]])
    );
    let other = "[-1,0.00,98.16,-0,1e3,1E+3,2.5e-2,18446744073709551616]\n";
    assert_eq!(arrays::<1>(other), Ok([vec![Value::OtherNumber; 8]]));
    let outside = [
        ("[01]\n", 3),
        ("[00]\n", 3),
        ("[-01]\n", 4),
        ("[+1]\n", 1),
        ("[-]\n", 2),
        ("[1.]\n", 3),
        ("[.5]\n", 1),
        ("[1e]\n", 3),
        ("[1e+]\n", 4),
        ("[8cf]\n", 2),
        ("[c0]\n", 1),
        ("[0x1f]\n", 2),
        ("[1_000]\n", 2),
    ];
    for (output, at) in outside {
        assert_eq!(leaves(output), Some(at), "{output:?}");
    }
}

/// A listing nests seven containers at the most, the array of its command
/// among them. The deepest listing the tool prints is a route listing of
/// iproute2 6.3.0 and later, in two shapes: a next hop whose `seg6local`
/// encapsulation holds a segment list, and a next hop whose `ip`
/// encapsulation holds an option. Each is taken, and one container more
/// in either, or eight arrays, leaves the form where the eighth opens.
/// The two listings are what the route printer of those releases writes
/// for such a route, by its source. A device with an XDP program, whose
/// object holds an array of attached programs, each an object with a
/// `prog` object, nests a sixth container and is taken, with one
/// container more inside it as well.
#[test]
fn a_listing_nests_seven_containers_and_no_eighth() {
    let segments = "[{\"type\":\"1\",\"dst\":\"2001:db8:2::/64\",\"table\":\"254\",\"protocol\":\"4\",\
                    \"scope\":\"0\",\"flags\":[],\"nexthops\":[{\"encap\":{\"encap_type\":\"seg6local\",\
                    \"action\":\"End.B6\",\"srh\":{\"segs\":[\"2001:db8::2\",\"2001:db8::1\"]}},\
                    \"dev\":\"eth0\",\"weight\":1,\"flags\":[]},{\"gateway\":\"fe80::1\",\"dev\":\"eth1\",\
                    \"weight\":1,\"flags\":[]}]}]\n";
    let options = "[{\"type\":\"1\",\"dst\":\"10.9.0.0/16\",\"table\":\"254\",\"protocol\":\"4\",\
                   \"scope\":\"0\",\"flags\":[],\"nexthops\":[{\"encap\":{\"encap_type\":\"ip\",\"id\":7,\
                   \"src\":\"0.0.0.0\",\"dst\":\"192.0.2.1\",\"ttl\":0,\"tos\":0,\"geneve_opts\":[{\"class\":258,\
                   \"type\":3,\"data\":\"0a0b\"}]},\"gateway\":\"10.0.0.1\",\"dev\":\"eth0\",\"weight\":1,\
                   \"flags\":[]}]}]\n";
    assert_eq!([leaves(segments), leaves(options)], [None, None]);
    let past_segments = segments.replace("\"2001:db8::1\"]", "[\"2001:db8::1\"]]");
    let eighth = past_segments.find("[\"2001:db8::1\"]]");
    assert!(eighth.is_some(), "premise: a segment that is an array");
    assert_eq!(leaves(&past_segments), eighth);
    let past_options = options.replace("\"data\":\"0a0b\"", "\"data\":{\"hex\":\"0a0b\"}");
    let eighth = past_options.find("{\"hex\"");
    assert!(
        eighth.is_some(),
        "premise: an option's member that is an object"
    );
    assert_eq!(leaves(&past_options), eighth);
    let xdp = "[{\"ifindex\":6,\"ifname\":\"ens6\",\"xdp\":{\"mode\":1,\"prog\":{\"id\":7,\
               \"tag\":\"a04f5eef06a7f555\",\"jited\":1},\"attached\":[{\"mode\":1,\"prog\":{\"id\":7,\
               \"tag\":\"a04f5eef06a7f555\",\"jited\":1}}]}}]\n";
    assert_eq!(named(xdp, 6), Ok(("ens6".to_owned(), vec![])));
    let deeper = xdp.replace("\"jited\":1}}]", "\"jited\":1,\"maps\":[]}}]");
    assert_ne!(
        deeper, xdp,
        "premise: the inner program holds one container more"
    );
    assert_eq!(named(&deeper, 6), Ok(("ens6".to_owned(), vec![])));
    assert_eq!(leaves("[[[[[[[]]]]]]]\n"), None);
    assert_eq!(leaves("[[[[[[[[]]]]]]]]\n"), Some(7));
    assert_eq!(leaves("[[[[[[[{}]]]]]]]\n"), Some(7));
}

/// The link listing of a CAN FD device whose driver gives TDC constants
/// nests a seventh container: inside `linkinfo` and `info_data` the tool
/// prints the object `data_bittiming_const`, its `tdc` object and inside
/// that an object for each of `tdcv`, `tdco` and `tdcf`. The listing
/// stands at the bound and is taken: it gives the ENI and the CAN device
/// their names, and the binder reads no member of the block. An eighth
/// container inside one of those objects leaves the form where it opens.
#[test]
fn a_can_fd_device_s_tdc_constants_nest_a_seventh_container_and_are_taken() {
    let listed = "[{\"ifindex\":6,\"ifname\":\"ens6\"},{\"ifindex\":9,\"ifname\":\"can0\",\"linkinfo\":{\
                  \"info_kind\":\"can\",\"info_data\":{\"data_bittiming_const\":{\"name\":\"mcp251xfd\",\
                  \"tdc\":{\"tdcv\":{\"min\":0,\"max\":63},\"tdco\":{\"min\":0,\"max\":63},\"tdcf\":{\"min\":0,\
                  \"max\":0}}}}}}]\n";
    assert_eq!(
        [named(listed, 6), named(listed, 9)],
        [
            Ok(("ens6".to_owned(), vec![])),
            Ok(("can0".to_owned(), vec![]))
        ]
    );
    let past = listed.replace("\"tdcf\":{\"min\":0,", "\"tdcf\":{\"steps\":[],\"min\":0,");
    let eighth = past.find("[],\"min\":0,\"max\":0}");
    assert!(
        eighth.is_some(),
        "premise: a container inside the last object"
    );
    assert_eq!(leaves(&past), eighth);
}

/// A member name stands once in an object: a second member of one name
/// leaves the form behind the object's close, in a device's object and in
/// an object nested in it. The same name in two objects is two members.
#[test]
fn a_member_name_stands_once_in_an_object() {
    let twice = "[{\"ifindex\":6,\"ifname\":\"ens6\",\"ifname\":\"if7\"}]\n";
    assert_eq!(leaves(twice), Some(twice.len() - 2));
    let nested = "[{\"ifindex\":6,\"ifname\":\"ens6\",\"linkinfo\":{\"a\":1,\"b\":2,\"a\":3}}]\n";
    assert_eq!(leaves(nested), Some(nested.len() - 3));
    let apart = "[{\"ifindex\":6,\"ifname\":\"ens6\",\"linkinfo\":{\"ifname\":\"x\"}},{\"ifindex\":7,\
                 \"ifname\":\"ens7\"}]\n";
    assert_eq!(named(apart, 6), Ok(("ens6".to_owned(), vec![])));
}

/// A link object gives `ifindex` as an unsigned whole number that fits 32
/// bits, `ifname` as a string and `altnames`, where it stands, as an array
/// of strings. One of the three in another type, a missing `ifindex` or
/// `ifname`, an `ifindex` with a sign, a fraction or an exponent are
/// refused by the member's name, and an element that is no object as
/// such, whichever
/// index is asked for; two objects with one `ifindex` are refused by the
/// index.
#[test]
fn a_link_object_gives_its_index_its_name_and_its_alternative_names_in_their_types() {
    let listing =
        |members: &str| format!("[{{\"ifindex\":5,\"ifname\":\"ens5\"}},{{{members}}}]\n");
    let own = "\"ifindex\":6,\"ifname\":\"ens6\"";
    assert_eq!(
        named(&listing(&format!("{own},\"altnames\":[\"a\",\"b\"]")), 6),
        Ok(("ens6".to_owned(), vec!["a".to_owned(), "b".to_owned()]))
    );
    assert_eq!(
        named(&listing(&format!("{own},\"altnames\":[]")), 6),
        Ok(("ens6".to_owned(), vec![]))
    );
    let refused = [
        ("\"ifname\":\"ens6\"", "ifindex"),
        ("\"ifindex\":\"6\",\"ifname\":\"ens6\"", "ifindex"),
        ("\"ifindex\":-6,\"ifname\":\"ens6\"", "ifindex"),
        ("\"ifindex\":6.0,\"ifname\":\"ens6\"", "ifindex"),
        ("\"ifindex\":6e0,\"ifname\":\"ens6\"", "ifindex"),
        ("\"ifindex\":4294967296,\"ifname\":\"ens6\"", "ifindex"),
        ("\"ifindex\":null,\"ifname\":\"ens6\"", "ifindex"),
        ("\"ifindex\":6", "ifname"),
        ("\"ifindex\":6,\"ifname\":6", "ifname"),
        ("\"ifindex\":6,\"ifname\":[\"ens6\"]", "ifname"),
        (
            "\"ifindex\":6,\"ifname\":\"ens6\",\"altnames\":\"a\"",
            "altnames",
        ),
        (
            "\"ifindex\":6,\"ifname\":\"ens6\",\"altnames\":[\"a\",7]",
            "altnames",
        ),
        (
            "\"ifindex\":6,\"ifname\":\"ens6\",\"altnames\":null",
            "altnames",
        ),
    ];
    for (members, member) in refused {
        for index in [5, 6] {
            assert_eq!(
                named(&listing(members), index),
                Err(Refusal::Member(member)),
                "{members} read for {index}"
            );
        }
    }
    assert_eq!(named("[6]\n", 6), Err(Refusal::Element));
    assert_eq!(named("[[]]\n", 6), Err(Refusal::Element));
    let twice = "[{\"ifindex\":6,\"ifname\":\"ens6\"},{\"ifindex\":6,\"ifname\":\"eth9\"}]\n";
    assert_eq!(named(twice, 6), Err(Refusal::Twice(6)));
    assert_eq!(named(twice, 5), Err(Refusal::Twice(6)));
    assert_eq!(named("[]\n", 6), Err(Refusal::Absent(6)));
}

/// The link at a release's index gives `link_type` and `address` as
/// strings, and holds the recorded MAC where the first reads `ether` and
/// the second spells that MAC. Another address, another link type, and
/// the type as `ip -N` prints it, hold it not; a missing member and one
/// in another type are refused by the member's name. The alias and the
/// group of the link are members of their own and name no type.
#[test]
fn the_link_at_the_index_gives_its_type_and_its_address_as_strings() {
    const MAC: [u8; 6] = [0x0a, 0x11, 0x22, 0x33, 0x44, 0x55];
    let holds = |members: &str| {
        let output = format!("[{{\"ifindex\":6,\"ifname\":\"ens6\"{members}}}]\n");
        let [devices] = arrays(&output)?;
        let read = links(&devices)?;
        device_at(&read, 6)?.holds_mac(MAC)
    };
    let ether = ",\"link_type\":\"ether\"";
    let own = ",\"address\":\"0a:11:22:33:44:55\"";
    assert_eq!(
        [
            holds(&format!("{ether}{own}")),
            holds(&format!("{ether},\"address\":\"0a:99:99:99:99:99\"")),
            holds(&format!(",\"link_type\":\"loopback\"{own}")),
            holds(&format!(",\"link_type\":\"[1]\"{own}")),
            holds(",\"link_type\":\"ipip\",\"address\":\"10.0.0.1\""),
            holds(&format!(
                ",\"group\":\"ether\",\"link_type\":\"none\"{own},\"ifalias\":\"link/ether 0a:11:22:33:44:55\""
            )),
        ],
        [
            Ok(true),
            Ok(false),
            Ok(false),
            Ok(false),
            Ok(false),
            Ok(false)
        ],
        "(the recorded MAC on an Ethernet link, another MAC, a loopback link, the numeric form of \
         the type, a tunnel, a link of no type whose group and alias read as the type and the MAC)"
    );
    let refused = [
        (own.to_owned(), "link_type"),
        (format!(",\"link_type\":1{own}"), "link_type"),
        (format!(",\"link_type\":null{own}"), "link_type"),
        (ether.to_owned(), "address"),
        (",\"link_type\":\"none\"".to_owned(), "address"),
        (format!("{ether},\"address\":11"), "address"),
        (
            format!("{ether},\"address\":[\"0a:11:22:33:44:55\"]"),
            "address",
        ),
    ];
    for (members, member) in refused {
        assert_eq!(holds(&members), Err(Refusal::Member(member)), "{members}");
    }
}

/// A member the binder does not read may hold any number of JSON's form:
/// the tool prints a bridge's timers as fractions under `-details`, and
/// the `link_netnsid` of a link whose peer's network namespace has no id
/// as `-1`. A listing that holds either gives the device at the index as
/// one without them does. The bridge's object is what iproute2 prints for
/// a bridge with its default settings, by its print path at 6.1.0 and
/// 6.10.0, less the members that hold no number; the other is a veth
/// device's.
#[test]
fn a_bridge_s_timers_and_a_link_netnsid_of_minus_one_leave_the_listing_its_devices() {
    let own = "{\"ifindex\":6,\"ifname\":\"ens6\",\"altnames\":[\"enp0s6\"]}";
    let bridge = "{\"ifindex\":9,\"ifname\":\"docker0\",\"mtu\":1500,\"link_type\":\"ether\",\
                  \"linkinfo\":{\"info_kind\":\"bridge\",\"info_data\":{\"forward_delay\":1500,\
                  \"hello_time\":200,\"max_age\":2000,\"ageing_time\":30000,\"stp_state\":0,\
                  \"priority\":32768,\"hello_timer\":0.00,\"tcn_timer\":0.00,\
                  \"topology_change_timer\":0.00,\"gc_timer\":98.16,\"vlan_default_pvid\":1}}}";
    let veth = "{\"ifindex\":11,\"link_index\":2,\"ifname\":\"veth0\",\"mtu\":1500,\
                \"link_type\":\"ether\",\"link_netnsid\":-1,\"linkinfo\":{\"info_kind\":\"veth\"}}";
    let named_in = |devices: &[&str]| named(&format!("[{}]\n", devices.join(",")), 6);
    let ens6 = Ok(("ens6".to_owned(), vec!["enp0s6".to_owned()]));
    assert_eq!(
        [
            named_in(&[own]),
            named_in(&[own, bridge]),
            named_in(&[veth, own]),
            named_in(&[bridge, own, veth]),
        ],
        [ens6.clone(), ens6.clone(), ens6.clone(), ens6]
    );
    // A device of such a listing still holds the index's word by its name.
    let holder = veth.replace("veth0", "if6");
    assert_eq!(
        named_in(&[own, &holder]),
        Err(Refusal::Held { index: 6, by: 11 })
    );
}

/// The IPv4 addresses the reader records for `ens6` where the `addr_info`
/// of its address listing holds `objects`.
fn addresses_of(objects: &str) -> Result<Vec<String>, Refusal> {
    let output = format!("[{{\"ifindex\":6,\"ifname\":\"ens6\",\"addr_info\":[{objects}]}}]\n");
    let [device] = arrays(&output)?;
    addressed(&device, "ens6").map(|device| device.addresses)
}

/// An object of the family `inet` with `members`, each led by its comma.
fn inet(members: &str) -> String {
    format!("{{\"family\":\"inet\"{members}}}")
}

/// The members of the smallest address the row takes: the local address,
/// the prefix length, the global scope as `-N` prints it and the device's
/// label.
const PLAIN: &str = ",\"local\":\"10.0.1.5\",\"prefixlen\":24,\"scope\":\"0\",\"label\":\"ens6\"";

/// An IPv4 address of `addr_info` is recorded as the words a release
/// replays: the local address and the prefix length, then `brd`, `metric`
/// and `noprefixroute` where the object holds them. `secondary`, `dynamic`
/// and the two lifetimes are read and recorded as no word, a lifetime as
/// any JSON number. An `inet6` object inside its row adds no word to the
/// recorded IPv4 addresses, between two IPv4 addresses and alone, and its
/// local address goes to `addresses6`; an empty `addr_info`
/// is a device with no address. The first object is what iproute2 prints
/// for an address a DHCP client leased, and the second for a secondary
/// address with no end of its lifetime.
#[test]
fn an_address_of_addr_info_is_taken_member_by_member_with_its_recorded_words() {
    let leased = inet(
        ",\"local\":\"10.0.1.5\",\"prefixlen\":24,\"metric\":1003,\"broadcast\":\"10.0.1.255\",\
         \"scope\":\"0\",\"dynamic\":true,\"noprefixroute\":true,\"label\":\"ens6\",\
         \"valid_life_time\":3000,\"preferred_life_time\":3000",
    );
    let second = inet(
        ",\"local\":\"10.0.1.6\",\"prefixlen\":32,\"scope\":\"0\",\"secondary\":true,\
         \"label\":\"ens6\",\"valid_life_time\":4294967295,\"preferred_life_time\":-1",
    );
    let link_local = "{\"family\":\"inet6\",\"local\":\"fe80::811:22ff:fe33:4455\",\
                      \"prefixlen\":64,\"scope\":\"253\",\"protocol\":\"3\",\"deprecated\":true}";
    let taken = |objects: &str, words: &[&str]| {
        let expected: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
        assert_eq!(addresses_of(objects), Ok(expected), "{objects}");
    };
    taken("", &[]);
    taken(
        &leased,
        &["10.0.1.5/24 brd 10.0.1.255 metric 1003 noprefixroute"],
    );
    taken(
        &format!("{leased},{link_local},{second}"),
        &[
            "10.0.1.5/24 brd 10.0.1.255 metric 1003 noprefixroute",
            "10.0.1.6/32",
        ],
    );
    taken(link_local, &[]);
    taken(&inet(PLAIN), &["10.0.1.5/24"]);
    taken(
        &inet(",\"local\":\"10.0.1.5\",\"prefixlen\":0,\"scope\":\"0\",\"label\":\"ens6\""),
        &["10.0.1.5/0"],
    );
    taken(
        &inet(&format!("{PLAIN},\"metric\":4294967295")),
        &["10.0.1.5/24 metric 4294967295"],
    );
    taken(
        &inet(&format!("{PLAIN},\"valid_life_time\":1.5e3")),
        &["10.0.1.5/24"],
    );
}

/// An address outside its row refuses under one word, the word of its
/// first fault in this order: an element that is no object of a family the
/// reader knows (`addresses`); the label (`label`); a local address that
/// is missing or no IPv4 address (`addresses`) or stands
/// inside 127.0.0.0/8 (`scope`); each member as printed, a peer's address
/// as `peer`, `deprecated` as `deprecated`, a scope other than `0` as
/// `scope` and every other member outside the row, or of another type or
/// range than the row's, as `addresses`; a missing scope (`scope`); a
/// missing prefix length (`addresses`). The rows with
/// two faults hold the order: a prefix length of 33 answers `addresses`
/// where the scope is missing as well, since the member is judged where
/// it is printed and the missing scope behind every member. Behind them, the listing's own object: one
/// object, of the device's name, with `addr_info` an array.
#[test]
fn an_address_outside_its_row_refuses_under_the_word_of_its_first_fault() {
    let with = |members: &str| inet(&format!("{PLAIN}{members}"));
    let less = |member: &str| {
        let kept: Vec<&str> = (PLAIN.split(',').skip(1))
            .filter(|kept| !kept.starts_with(&format!("\"{member}\"")))
            .collect();
        inet(&format!(",{}", kept.join(",")))
    };
    let swapped = |from: &str, to: &str| inet(&PLAIN.replace(from, to));
    let loopback = ",\"local\":\"127.0.0.2\",\"prefixlen\":8,\"scope\":\"0\"";
    let rows: Vec<(String, &str)> = vec![
        ("7".to_owned(), "addresses"),
        ("\"inet\"".to_owned(), "addresses"),
        (format!("{{{}}}", &PLAIN[1..]), "addresses"),
        (format!("{{\"family\":2{PLAIN}}}"), "addresses"),
        (format!("{{\"family\":\"link\"{PLAIN}}}"), "addresses"),
        (less("label"), "label"),
        (
            swapped("\"label\":\"ens6\"", "\"label\":\"ens6:1\""),
            "label",
        ),
        (swapped("\"label\":\"ens6\"", "\"label\":6"), "label"),
        (
            inet(&format!("{loopback},\"deprecated\":true,\"label\":\"lo\"")),
            "label",
        ),
        (
            inet(&format!(
                "{loopback},\"deprecated\":true,\"label\":\"ens6\""
            )),
            "scope",
        ),
        (
            swapped("\"local\":\"10.0.1.5\"", "\"local\":167772421"),
            "addresses",
        ),
        (
            swapped("\"local\":\"10.0.1.5\"", "\"local\":\"10.0.1\""),
            "addresses",
        ),
        (
            swapped("\"local\":\"10.0.1.5\"", "\"local\":\"fe80::1\""),
            "addresses",
        ),
        (swapped("\"prefixlen\":24", "\"prefixlen\":33"), "addresses"),
        (
            swapped("\"prefixlen\":24", "\"prefixlen\":\"24\""),
            "addresses",
        ),
        (swapped("\"prefixlen\":24", "\"prefixlen\":-1"), "addresses"),
        (
            swapped("\"prefixlen\":24", "\"prefixlen\":24.0"),
            "addresses",
        ),
        (with(",\"metric\":4294967296"), "addresses"),
        (with(",\"metric\":\"5\""), "addresses"),
        (with(",\"metric\":1.5"), "addresses"),
        (with(",\"broadcast\":\"10.0.1\""), "addresses"),
        (with(",\"broadcast\":167772671"), "addresses"),
        (swapped("\"scope\":\"0\"", "\"scope\":\"253\""), "scope"),
        (swapped("\"scope\":\"0\"", "\"scope\":\"global\""), "scope"),
        (swapped("\"scope\":\"0\"", "\"scope\":0"), "scope"),
        (less("scope"), "scope"),
        (with(",\"noprefixroute\":false"), "addresses"),
        (with(",\"secondary\":\"true\""), "addresses"),
        (with(",\"dynamic\":false"), "addresses"),
        (with(",\"valid_life_time\":\"forever\""), "addresses"),
        (with(",\"preferred_life_time\":true"), "addresses"),
        (with(",\"address\":\"10.0.1.6\""), "peer"),
        (with(",\"deprecated\":true"), "deprecated"),
        (with(",\"deprecated\":false"), "deprecated"),
        (with(",\"anycast\":\"10.0.1.0\""), "addresses"),
        (with(",\"protocol\":\"5\""), "addresses"),
        (with(",\"tentative\":true"), "addresses"),
        (with(",\"ifa_flags\":\"800\""), "addresses"),
        (with(",\"stable-privacy\":true"), "addresses"),
        (
            with(",\"deprecated\":true,\"address\":\"10.0.1.6\""),
            "deprecated",
        ),
        (
            with(",\"address\":\"10.0.1.6\",\"deprecated\":true"),
            "peer",
        ),
        (with(",\"tentative\":true,\"deprecated\":true"), "addresses"),
        (
            inet(",\"local\":\"10.0.1.5\",\"prefixlen\":24,\"label\":\"ens6\",\"tentative\":true"),
            "addresses",
        ),
        (inet(",\"local\":\"10.0.1.5\",\"label\":\"ens6\""), "scope"),
        (
            inet(",\"local\":\"10.0.1.5\",\"prefixlen\":33,\"label\":\"ens6\""),
            "addresses",
        ),
        (less("local"), "addresses"),
        (less("prefixlen"), "addresses"),
    ];
    for (object, word) in rows {
        assert_eq!(
            addresses_of(&object),
            Err(Refusal::Address(word)),
            "{object}"
        );
    }
    let listed = |output: &str| {
        let [device] = arrays(output)?;
        addressed(&device, "ens6").map(|device| device.altnames)
    };
    let own = "{\"ifindex\":6,\"ifname\":\"ens6\",\"altnames\":[\"enp0s6\"],\"addr_info\":[]}";
    assert_eq!(listed(&format!("[{own}]\n")), Ok(vec!["enp0s6".to_owned()]));
    for (output, refusal) in [
        ("[]\n".to_owned(), Refusal::Device),
        (format!("[{own},{own}]\n"), Refusal::Device),
        (
            "[{\"ifindex\":7,\"ifname\":\"ens7\",\"addr_info\":[]}]\n".to_owned(),
            Refusal::Device,
        ),
        (
            "[{\"ifindex\":6,\"ifname\":\"ens6\"}]\n".to_owned(),
            Refusal::Member("addr_info"),
        ),
        (
            "[{\"ifindex\":6,\"ifname\":\"ens6\",\"addr_info\":{}}]\n".to_owned(),
            Refusal::Member("addr_info"),
        ),
        (
            "[{\"ifname\":\"ens6\",\"addr_info\":[]}]\n".to_owned(),
            Refusal::Member("ifindex"),
        ),
    ] {
        assert_eq!(listed(&output), Err(refusal), "{output}");
    }
}

/// An entry of a neighbor listing by device gives its address as an IPv4
/// address, its hardware address as the string the tool printed, its
/// states as the words of the `state` array, `None` where the entry holds
/// none, and whether it holds the member `proxy`. A `dev` that names the
/// device the listing was asked by, a `protocol` string and a member the
/// row does not name leave the entry as it is. An entry outside the row is
/// refused by the member that stands outside it, and an element that is no
/// object by the word `element`, wherever it stands in the listing. An
/// address that a second entry of the array holds is refused by `dst`,
/// whatever the two entries hold beside it.
#[test]
fn a_neighbor_entry_gives_its_address_its_hardware_address_its_states_and_its_proxy_flag() {
    type Read = (String, Option<String>, Option<Vec<String>>, bool);
    let owned = |states: &[&str]| states.iter().map(|state| (*state).to_owned()).collect();
    let read = |entries: &str| {
        let [listed] = arrays(&format!("[{entries}]\n")).unwrap();
        let fields = |entry: &Neighbor<'_>| -> Read {
            let lladdr = entry.link_address.map(str::to_owned);
            let states = entry.states.as_deref().map(owned);
            (entry.address.to_string(), lladdr, states, entry.proxy)
        };
        neighbors(&listed, "ens6").map(|entries| entries.iter().map(fields).collect::<Vec<_>>())
    };
    let entry = |address: &str, lladdr: Option<&str>, states: Option<&[&str]>, proxy| -> Read {
        let lladdr = lladdr.map(str::to_owned);
        (address.to_owned(), lladdr, states.map(owned), proxy)
    };
    let reachable =
        "{\"dst\":\"10.0.1.9\",\"lladdr\":\"0a:00:00:00:01:09\",\"state\":[\"REACHABLE\"]}";
    assert_eq!(read(""), Ok(vec![]));
    assert_eq!(
        read(&format!(
            "{reachable},{{\"dst\":\"10.0.1.40\",\"proxy\":null}},{{\"dst\":\"10.0.1.20\"}},\
             {{\"dst\":\"10.0.1.21\",\"dev\":\"ens6\",\"lladdr\":\"x\",\"router\":null,\
             \"state\":[\"STALE\",\"GONE\"],\"protocol\":\"a b\",\"later\":[7]}},\
             {{\"dst\":\"10.0.1.22\",\"state\":[]}}"
        )),
        Ok(vec![
            entry(
                "10.0.1.9",
                Some("0a:00:00:00:01:09"),
                Some(&["REACHABLE"]),
                false
            ),
            entry("10.0.1.40", None, None, true),
            entry("10.0.1.20", None, None, false),
            entry("10.0.1.21", Some("x"), Some(&["STALE", "GONE"]), false),
            entry("10.0.1.22", None, Some(&[]), false),
        ])
    );
    let refused = [
        ("7", "element"),
        ("[]", "element"),
        ("{\"lladdr\":\"0a:00:00:00:01:09\"}", "dst"),
        ("{\"dst\":7}", "dst"),
        ("{\"dst\":\"10.0.1\"}", "dst"),
        ("{\"dst\":\"fe80::1\"}", "dst"),
        ("{\"dst\":\"10.0.1.9\",\"lladdr\":7}", "lladdr"),
        ("{\"dst\":\"10.0.1.9\",\"state\":\"REACHABLE\"}", "state"),
        (
            "{\"dst\":\"10.0.1.9\",\"state\":[\"REACHABLE\",7]}",
            "state",
        ),
        ("{\"dst\":\"10.0.1.9\",\"protocol\":4}", "protocol"),
        ("{\"dst\":\"10.0.1.9\",\"dev\":6}", "dev"),
        ("{\"dst\":\"10.0.1.9\",\"dev\":\"ens5\"}", "dev"),
    ];
    for (outside, member) in refused {
        for entries in [outside.to_owned(), format!("{reachable},{outside}")] {
            assert_eq!(read(&entries), Err(Refusal::Neighbor(member)), "{entries}");
        }
    }
    let again = [
        reachable,
        "{\"dst\":\"10.0.1.9\"}",
        "{\"dst\":\"10.0.1.9\",\"proxy\":null}",
    ];
    for second in again {
        let entries = format!("{reachable},{{\"dst\":\"10.0.1.20\"}},{second}");
        assert_eq!(read(&entries), Err(Refusal::Neighbor("dst")), "{entries}");
    }
}

/// The listing of every device's proxy entries gives each entry's device,
/// `None` for an entry of no device, under any name: one address may
/// stand once for each device and once for none. An entry without the
/// member `proxy` is refused by that word, a `dev` that is no string by
/// `dev`, and an address that stands twice for one device, or twice for
/// none, by `dst`.
#[test]
fn a_proxy_listing_gives_each_entry_s_device_and_holds_each_to_the_proxy_member() {
    let read = |entries: &str| {
        let [listed] = arrays(&format!("[{entries}]\n")).unwrap();
        let fields = |entry: &Neighbor<'_>| {
            let device = entry.device.map(str::to_owned);
            (entry.address.to_string(), device)
        };
        proxies(&listed).map(|entries| entries.iter().map(fields).collect::<Vec<_>>())
    };
    let entry = |address: &str, device: Option<&str>| {
        let device = device.map(str::to_owned);
        (address.to_owned(), device)
    };
    assert_eq!(read(""), Ok(vec![]));
    assert_eq!(
        read(
            "{\"dst\":\"10.0.1.9\",\"proxy\":null},\
             {\"dst\":\"10.0.1.9\",\"dev\":\"ens6\",\"proxy\":null},\
             {\"dst\":\"10.0.1.9\",\"dev\":\"ens7\",\"proxy\":null},\
             {\"dst\":\"10.0.1.40\",\"dev\":\"a b\",\"proxy\":7}"
        ),
        Ok(vec![
            entry("10.0.1.9", None),
            entry("10.0.1.9", Some("ens6")),
            entry("10.0.1.9", Some("ens7")),
            entry("10.0.1.40", Some("a b")),
        ])
    );
    let unbound = "{\"dst\":\"10.0.1.9\",\"proxy\":null}";
    let bound = "{\"dst\":\"10.0.1.9\",\"dev\":\"ens7\",\"proxy\":null}";
    let refused = [
        ("{\"dst\":\"10.0.1.9\"}".to_owned(), "proxy"),
        (
            format!("{unbound},{{\"dst\":\"10.0.1.40\",\"dev\":\"ens6\"}}"),
            "proxy",
        ),
        (
            "{\"dst\":\"10.0.1.9\",\"dev\":6,\"proxy\":null}".to_owned(),
            "dev",
        ),
        (format!("{unbound},{bound},{unbound}"), "dst"),
        (format!("{bound},{unbound},{bound}"), "dst"),
    ];
    for (entries, member) in refused {
        assert_eq!(read(&entries), Err(Refusal::Neighbor(member)), "{entries}");
    }
}
