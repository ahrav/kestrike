use super::binder::{BindError, BindRequest, EniRequest};
use super::binder_tests::{ALLOWLISTED, PEERS, neighbors_untouched, new_binder, untouched};
use super::eni::{EniClass, EniClasses, EniError};
use super::fake_links::{self, Address, Link};
use super::fake_routes::{self, Hop, READ4, READ6, Route, Rule};
use super::fake_routes4;
use super::fixture::{ENI, ENI_MAC, FakeKernel, FakeMetadata, Fixture};

pub(super) const ROUTES: &str = "ip -4 -o route show table all dev ens6";
const RULES: &str = "ip -4 -o rule show";
const DEVICE: &str = "ip -json -details -N addr show dev ens6";

const HOST_RULES: &str =
    "0:\tfrom all lookup local\n32766:\tfrom all lookup main\n32767:\tfrom all lookup default\n";
const MAIN: &str = "10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 513\n\
                    default via 10.0.1.1 proto dhcp src 10.0.1.5 metric 513\n";
const POLICY: &str = "default via 10.0.1.1 table 10001 proto dhcp src 10.0.1.5 metric 513\n\
                      10.0.1.0/24 table 10001 proto dhcp scope link src 10.0.1.5 metric 513\n";
const LOCAL: &str = "local 10.0.1.5 table local proto kernel scope host src 10.0.1.5\n\
                     broadcast 10.0.1.255 table local proto kernel scope link src 10.0.1.5\n";
const POLICY_RULE: &str = "32765:\tfrom 10.0.1.5 lookup 10001\n";

/// Scripts `output` for `command`. A printed IPv4 route listing is scripted with the other forms
/// of the same routes, which a capture reads (`fake_routes4::list`).
pub(super) fn set(kernel: &FakeKernel, command: &str, output: Option<String>) {
    kernel.outputs.borrow_mut().insert(command.into(), output);
    if command.starts_with("ip -4 -o route show") {
        fake_routes4::list(kernel);
    }
}

fn set_addresses(kernel: &FakeKernel, addresses: &[Address]) {
    fake_links::script_addresses(kernel, &fake_links::ens6(), addresses);
}

fn labeled() -> Address {
    fake_links::ens6_address().label("ens6:1")
}

/// A rule that selects by a device whose name holds a newline, as `ip`
/// prints it: the words behind the newline stand on a line no index leads.
const RULE_WITH_A_NEWLINE: &str = "100:\tfrom all iif x\nwords behind a newline\n";
/// The name of that rule's device.
const NAME_WITH_A_NEWLINE: &str = "x\nwords behind a newline";

/// Scripts `kernel` to print `rules` as its IPv4 rule listing. Where the
/// text ends with [`RULE_WITH_A_NEWLINE`], whose printed line the
/// fixture's kernel cannot cut into a rule's members, it scripts as well
/// what the capture's program of the links and the IPv4 rules prints on
/// the same host: the kernel's three rules, the rule of [`POLICY_RULE`]
/// where `rules` holds it, and that rule with its device's name as one
/// string; and a link listing in which the fixture's other device holds
/// that name, as the device a rule selects by does.
fn set_rules(kernel: &FakeKernel, rules: &str) {
    set(kernel, RULES, Some(rules.into()));
    let Some(ahead) = rules.strip_suffix(RULE_WITH_A_NEWLINE) else {
        return;
    };
    let own = |priority, table| Rule::lookup(priority, table).protocol(2);
    let mut listed = vec![own(0, 255), own(32766, 254), own(32767, 253)];
    if ahead.ends_with(POLICY_RULE) {
        let policy = Rule::lookup(32765, 10001).from("10.0.1.5", None);
        listed.push(policy.protocol(0));
    }
    let stray = format!(
        ",{{\"priority\":100,\"src\":\"all\",\"iif\":{},\"protocol\":\"0\"}}]\n",
        fake_links::quoted(NAME_WITH_A_NEWLINE)
    );
    let listed = fake_routes::rules_json(&listed).replacen("]\n", &stray, 1);
    set(kernel, READ4[1], Some(listed));
    let links = [
        Link::ether(5, "ens5", "0a:00:00:00:00:01").altname(NAME_WITH_A_NEWLINE),
        fake_links::ens6(),
    ];
    set(kernel, READ4[0], Some(fake_links::json_numeric(&links)));
}

fn listed(entries: &[&str]) -> EniClass {
    EniClass {
        listed: entries.iter().map(|entry| (*entry).to_owned()).collect(),
        whole: true,
    }
}

fn unread(class: &EniClass) -> bool {
    class.listed.is_empty() && !class.whole
}

#[test]
fn the_capture_returns_its_first_refusal_over_the_listings_of_a_configured_second_interface() {
    let both = format!("{HOST_RULES}{POLICY_RULE}");
    let stray = format!("{both}{RULE_WITH_A_NEWLINE}");
    let every = || Some(format!("{MAIN}{POLICY}{LOCAL}"));
    let refused = |what| Err(EniError::Unverifiable(what));
    let plain = fake_links::ens6_address;
    type Row<'a> = (
        &'a str,
        Option<String>,
        Address,
        &'a str,
        Result<(), EniError>,
    );
    let rows: [Row<'_>; 8] = [
        ("every class", every(), plain(), &both, refused("routes")),
        (
            "the policy routes alone",
            Some(format!("{POLICY}{LOCAL}")),
            plain(),
            HOST_RULES,
            refused("routes"),
        ),
        (
            "the rule and the default",
            Some(format!("{MAIN}{LOCAL}")),
            plain(),
            &both,
            refused("rules"),
        ),
        (
            "the default alone",
            Some(format!("{MAIN}{LOCAL}")),
            plain(),
            HOST_RULES,
            Ok(()),
        ),
        (
            "the kernel's entries alone",
            Some(LOCAL.into()),
            plain(),
            HOST_RULES,
            Ok(()),
        ),
        ("a failed run", None, plain(), &both, refused("ip")),
        (
            "a labeled address",
            every(),
            labeled(),
            &both,
            refused("label"),
        ),
        (
            "a line behind a rule's newline",
            every(),
            plain(),
            &stray,
            refused("text"),
        ),
    ];
    for (name, routes, address, rules, expected) in rows {
        let fixture = Fixture::new(512);
        let kernel = fake_routes4::kernel(&fixture.host);
        set(&kernel, ROUTES, routes);
        set_addresses(&kernel, &[address]);
        set_rules(&kernel, rules);
        let state = fake_routes4::net_state(&fixture.host, &kernel, "ens6");
        assert_eq!(state.map(drop), expected, "{name}");
    }
}

const ROUTE_TABLE: &str = "Iface\tDestination\tGateway\tFlags\tRefCnt\tUse\tMetric\tMask\tMTU\tWindow\tIRTT\n\
    ens5\t00000000\t0100000A\t0003\t0\t0\t0\t00000000\t0\t0\t0\n\
    ens6\t0001000A\t00000000\t0001\t0\t0\t513\t00FFFFFF\t0\t0\t0\n";
const ENS6_DEFAULT: &str = "ens6\t00000000\t0101000A\t0003\t0\t0\t513\t00000000\t0\t0\t0\n";

#[test]
fn a_configured_second_interface_refuses_with_management_and_lists_its_three_classes() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    set(
        &binder.kernel,
        ROUTES,
        Some(format!("{MAIN}{POLICY}{LOCAL}")),
    );
    set(
        &binder.kernel,
        RULES,
        Some(format!("{HOST_RULES}{POLICY_RULE}")),
    );
    let metadata = FakeMetadata::new();
    let manifest = Fixture::manifest_of(&binder.host);
    let request = BindRequest {
        device: None,
        eni: Some(EniRequest {
            id: ENI,
            peers: &PEERS,
            metadata: &metadata,
        }),
        posture: ALLOWLISTED,
        wc: &manifest,
        others: &[],
    };
    // Each route as the tool's JSON holds it under `-details -N`, member by member in the tool's
    // order: the type, the destination, the gateway, the device, the table, the protocol (16 is
    // the number of `dhcp`), the scope, the preferred source and the metric.
    let every = EniClasses {
        defaults: listed(&[
            "type 1 dst default gateway 10.0.1.1 dev ens6 table 254 protocol 16 scope 0 prefsrc \
             10.0.1.5 metric 513",
        ]),
        tables: listed(&[
            "type 1 dst default gateway 10.0.1.1 dev ens6 table 10001 protocol 16 scope 0 prefsrc \
             10.0.1.5 metric 513",
            "type 1 dst 10.0.1.0/24 dev ens6 table 10001 protocol 16 scope 253 prefsrc 10.0.1.5 \
             metric 513",
        ]),
        rules: listed(&["32765: from 10.0.1.5 lookup 10001"]),
    };
    let (bound, _, classes, _) = binder.bind_listed(&request);
    assert!(
        matches!(bound, Err(BindError::Eni(EniError::Unverifiable("routes")))),
        "premise: with no default route in the kernel's route table the capture's refusal stands: {bound:?}"
    );
    assert_eq!(classes, every);
    fixture.file(
        "proc/thread-self/net/route",
        &format!("{ROUTE_TABLE}{ENS6_DEFAULT}"),
    );
    let (bound, _, classes, _) = binder.bind_listed(&request);
    assert!(
        matches!(bound, Err(BindError::Eni(EniError::Management))),
        "{bound:?}"
    );
    assert_eq!(classes, every);
    set(&binder.kernel, ROUTES, None);
    let (bound, _, classes, _) = binder.bind_listed(&request);
    assert!(
        matches!(bound, Err(BindError::Eni(EniError::Management))),
        "{bound:?}"
    );
    // The listing of the routes failed and the printed listing of the rules, a run of another
    // program, did not: the route classes are unread and the rules stand.
    for class in [&classes.defaults, &classes.tables] {
        assert!(unread(class), "a failed `ip` run: {classes:?}");
    }
    assert_eq!(classes.rules, every.rules, "a failed `ip` run");
    assert!(!fixture.state_dir().join("mappings").exists());
    assert_reads_alone(&binder);
}

fn read(fixture: &Fixture, kernel: &FakeKernel) -> (Result<(), EniError>, EniClasses) {
    let (state, kept) = fixture.host.net_state_listed(kernel, None, "ens6", None);
    (state.map(drop), kept.classes())
}

#[test]
fn a_class_reads_none_only_where_the_capture_read_its_listings_whole() {
    let none = EniClass {
        listed: Vec::new(),
        whole: true,
    };
    let fixture = Fixture::new(512);
    let kernel = fake_routes4::kernel(&fixture.host);
    let (state, classes) = read(&fixture, &kernel);
    assert_eq!(state, Ok(()));
    assert_eq!(
        classes,
        EniClasses {
            defaults: none.clone(),
            tables: none.clone(),
            rules: none.clone(),
        }
    );
    let other = "default via 10.0.0.1 dev ens5 proto dhcp src 10.0.0.4 metric 100\n\
                 10.0.9.0/24 dev ens5 table 10000 proto static\n\
                 local 10.0.1.5 dev ens6 table local proto kernel scope host src 10.0.1.5\n";
    set(&kernel, "ip -4 -o route show table all", Some(other.into()));
    let (state, classes) = read(&fixture, &kernel);
    assert_eq!(
        state,
        Ok(()),
        "premise: another device's routes refuse nothing"
    );
    assert_eq!(
        (&classes.defaults, &classes.tables),
        (&none, &none),
        "a route of the complete listing that names another device"
    );
    // A route object outside its row: a gateway that is a number.
    set(
        &kernel,
        fake_routes4::ROUTES4,
        Some(format!(
            "[{OWN4},{{\"type\":\"1\",\"dst\":\"10.5.0.0/16\",\"gateway\":7,\"dev\":\"ens6\",\
             \"table\":\"254\",\"protocol\":\"3\",\"scope\":\"0\",\"flags\":[]}},{LOCAL4}]\n"
        )),
    );
    let (state, classes) = read(&fixture, &kernel);
    assert_eq!(state, Err(EniError::Unverifiable("routes")));
    assert!(
        unread(&classes.defaults) && unread(&classes.tables),
        "a route object the reader cannot take: {classes:?}"
    );
    assert_eq!(classes.rules, none);
    let fixture = Fixture::new(512);
    let kernel = fake_routes4::kernel(&fixture.host);
    fixture.file("proc/thread-self/net/if_inet6", "");
    set(&kernel, RULES, Some(format!("{HOST_RULES}{POLICY_RULE}")));
    set(&kernel, READ6[2], None);
    let (state, classes) = read(&fixture, &kernel);
    assert_eq!(state, Err(EniError::Unverifiable("ip")));
    assert!(
        unread(&classes.defaults) && unread(&classes.tables),
        "a failed IPv6 run: {classes:?}"
    );
    assert_eq!(
        classes.rules,
        EniClass {
            listed: vec!["32765: from 10.0.1.5 lookup 10001".to_owned()],
            whole: false,
        }
    );
    let fixture = Fixture::new(512);
    let kernel = fake_routes4::kernel(&fixture.host);
    let other = fake_links::Link::ether(4, "ens7", ENI_MAC);
    let listing = fake_links::addressed(&other, &[fake_links::ens6_address()]);
    set(&kernel, DEVICE, Some(listing));
    let (state, classes) = read(&fixture, &kernel);
    assert_eq!(state, Err(EniError::Unverifiable("ip")));
    for class in [&classes.defaults, &classes.tables, &classes.rules] {
        assert!(
            unread(class),
            "an address listing of another device gives no address and no name: {classes:?}"
        );
    }
    let stray = format!("{HOST_RULES}{RULE_WITH_A_NEWLINE}");
    // The routes of the listing each row scripts, by their members: the printed rule listing
    // with a line that no index leads stands for no rule, and the routes are read from a
    // listing of their own.
    let routed = EniClasses {
        defaults: listed(&[
            "type 1 dst default gateway 10.0.1.1 dev ens6 table 254 protocol 16 scope 0 prefsrc \
             10.0.1.5 metric 513",
        ]),
        tables: listed(&[
            "type 1 dst default gateway 10.0.1.1 dev ens6 table 10001 protocol 16 scope 0 prefsrc \
             10.0.1.5 metric 513",
            "type 1 dst 10.0.1.0/24 dev ens6 table 10001 protocol 16 scope 253 prefsrc 10.0.1.5 \
             metric 513",
        ]),
        rules: EniClass::default(),
    };
    for (name, address, rules, refusal, expected) in [
        (
            "a labeled address",
            labeled(),
            HOST_RULES,
            "label",
            EniClasses::default(),
        ),
        (
            "a line behind a rule's newline",
            fake_links::ens6_address(),
            stray.as_str(),
            "text",
            routed,
        ),
        (
            "an address with a prefix length of 33",
            Address {
                prefix: 33,
                ..fake_links::ens6_address()
            },
            HOST_RULES,
            "addresses",
            EniClasses::default(),
        ),
    ] {
        let fixture = Fixture::new(512);
        let kernel = fake_routes4::kernel(&fixture.host);
        set(&kernel, ROUTES, Some(format!("{MAIN}{POLICY}{LOCAL}")));
        set_addresses(&kernel, &[address]);
        set_rules(&kernel, rules);
        let (state, classes) = read(&fixture, &kernel);
        assert_eq!(state, Err(EniError::Unverifiable(refusal)), "{name}");
        assert_eq!(classes, expected, "{name}");
    }
}

#[test]
fn the_ipv6_listings_and_the_altnames_feed_the_classes() {
    let fixture = Fixture::new(512);
    let kernel = fake_routes4::kernel(&fixture.host);
    fixture.file(
        "proc/thread-self/net/if_inet6",
        "fe80000000000000081122fffe334455 03 40 20 80     ens6\n",
    );
    let default = Route::to("default")
        .via("fe80::1")
        .dev("ens6")
        .protocol(9)
        .behind(",\"expires\":1700");
    let policy = Route::to("2001:db8::/64")
        .dev("ens6")
        .table(10001)
        .protocol(4);
    kernel.routes6.replace(listed6(&[default, policy]));
    fake_links::script_addresses(
        &kernel,
        &fake_links::ens6().altname("enp0s6"),
        &[fake_links::ens6_address()],
    );
    kernel.rules6.replace(vec![
        Rule::lookup(0, 255).protocol(2),
        Rule::lookup(32765, 10001).iif("enp0s6"),
        Rule::lookup(32766, 254).protocol(2),
    ]);
    let (state, classes) = read(&fixture, &kernel);
    assert_eq!(state, Err(EniError::Unverifiable("routes")));
    let default6 = "type 1 dst default gateway fe80::1 dev ens6 table 254 protocol 9 scope 0 \
                    metric 1024 expires 1700 pref medium";
    let policy6 = "type 1 dst 2001:db8::/64 dev ens6 table 10001 protocol 4 scope 0 metric 1024 \
                   pref medium";
    assert_eq!(
        classes,
        EniClasses {
            defaults: listed(&[default6]),
            tables: listed(&[policy6]),
            rules: listed(&["priority 32765 src all iif enp0s6 table 10001 protocol 3"]),
        }
    );
}

#[test]
fn the_classes_of_a_bind_are_those_of_the_capture_whose_refusal_stands() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let first = std::collections::VecDeque::from([Some(HOST_RULES.to_owned())]);
    binder
        .kernel
        .queued
        .borrow_mut()
        .insert(RULES.into(), first);
    set(
        &binder.kernel,
        RULES,
        Some(format!("{HOST_RULES}{POLICY_RULE}")),
    );
    let metadata = FakeMetadata::new();
    let manifest = Fixture::manifest_of(&binder.host);
    let request = BindRequest {
        device: None,
        eni: Some(EniRequest {
            id: ENI,
            peers: &PEERS,
            metadata: &metadata,
        }),
        posture: ALLOWLISTED,
        wc: &manifest,
        others: &[],
    };
    let (bound, _, classes, _) = binder.bind_listed(&request);
    assert!(
        matches!(bound, Err(BindError::Eni(EniError::Unverifiable("rules")))),
        "{bound:?}"
    );
    let captures = (binder.kernel.runs.borrow().iter())
        .filter(|run| *run == RULES)
        .count();
    assert_eq!(captures, 2, "premise: the second check's capture refused");
    assert_eq!(
        classes.rules,
        listed(&["32765: from 10.0.1.5 lookup 10001"])
    );
    assert!(!fixture.state_dir().join("mappings").exists());
    assert_reads_alone(&binder);
}

fn eni_bind<'r>(
    metadata: &'r FakeMetadata,
    manifest: &'r super::wc::WcManifest,
) -> BindRequest<'r> {
    BindRequest {
        device: None,
        eni: Some(EniRequest {
            id: ENI,
            peers: &PEERS,
            metadata,
        }),
        posture: ALLOWLISTED,
        wc: manifest,
        others: &[],
    }
}

#[test]
fn a_device_event_at_the_classes_reading_leaves_the_bind_s_result() {
    let none = EniClass {
        listed: Vec::new(),
        whole: true,
    };
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let metadata = FakeMetadata::new();
    let manifest = Fixture::manifest_of(&binder.host);
    let counter = fixture.host.sys.join("kernel/uevent_seqnum");
    let moved = counter.clone();
    let ahead = super::replay_control::ahead_of("classesRead", move || {
        std::fs::write(&moved, "7066\n").unwrap();
    });
    let (bound, _, classes, _) = binder.bind_listed(&eni_bind(&metadata, &manifest));
    drop(ahead);
    assert_eq!(
        std::fs::read_to_string(&counter).unwrap(),
        "7066\n",
        "premise: the event ran at the classes' reading"
    );
    assert!(bound.is_ok(), "{bound:?}");
    assert_eq!(
        classes,
        EniClasses {
            defaults: none.clone(),
            tables: none.clone(),
            rules: none,
        }
    );
}

pub(super) const COMPLETE: &str = "ip -4 -o route show table all";
pub(super) use super::fixture::ROOT6;
const LINK_LOCAL6: &str = "fe80000000000000081122fffe334455 03 40 20 80     ens6\n";
/// The ENI's link-local address of [`LINK_LOCAL6`], as `ip` prints it.
const ADDRESS6: &str = "fe80::811:22ff:fe33:4455";

/// While the ENI holds its link-local address, the kernel keeps the link-local prefix route in the
/// main table and the address and multicast routes in the local table.
pub(super) fn derived6() -> Vec<Route> {
    vec![
        Route::link_local("ens6"),
        Route::local(ADDRESS6, "ens6"),
        Route::multicast("ens6"),
    ]
}

/// The `::1` route shows that the listing includes the local table.
fn listed6(more: &[Route]) -> Vec<Route> {
    let own = std::iter::once(Route::local("::1", "lo")).chain(derived6());
    own.chain(more.iter().cloned()).collect()
}

pub(super) const OWN: &str = "10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003\n";
pub(super) const LOCAL_COPY: &str =
    "local 10.0.1.5 dev ens6 table local proto kernel scope host src 10.0.1.5\n";
/// The route of [`OWN`] as the tool's JSON holds it under `-details -N`.
const OWN4: &str = r#"{"type":"1","dst":"10.0.1.0/24","dev":"ens6","table":"254","protocol":"2","scope":"253","prefsrc":"10.0.1.5","metric":1003,"flags":[]}"#;
/// The route of [`LOCAL_COPY`] in that form: the local-table entry of the device's address,
/// which shows a listing to be of every table.
const LOCAL4: &str = r#"{"type":"2","dst":"10.0.1.5","dev":"ens6","table":"255","protocol":"2","scope":"254","prefsrc":"10.0.1.5","flags":[]}"#;

fn whole(entries: &[&str]) -> EniClass {
    listed(entries)
}

fn short(entries: &[&str]) -> EniClass {
    EniClass {
        whole: false,
        ..listed(entries)
    }
}

/// Each row is a host's IPv4 routes, as the printed listing a case scripts
/// with its other forms or as the tool's JSON itself, with the capture's
/// refusal and the two route classes. A class lists a route by its
/// members, so an encapsulation with an action's table, in the place of
/// which a printed line held words the reader could not place, is read
/// whole, and the routes on each side of a route with a program's
/// annotation are listed. The classes are short beside a route with a
/// program, which the capture rests on no member of, and beside what a
/// capture cannot
/// place under a device: an element that is no route, a member that
/// holds no one word, a next hop on the device, a nexthop object that
/// names no other device, and a route with no device and no next hop.
/// A route of another table that the complete listing alone names under
/// the device stands in its class, which is short: the listing by device,
/// the check of the complete one, lacks it.
#[test]
fn a_route_the_reader_cannot_place_leaves_the_route_classes_short_and_the_rules_whole() {
    let policy = "10.8.0.0/16 via 10.0.1.1 table 7";
    let beyond = "10.9.0.0/16 via 10.0.1.1 table 8";
    // The two routes by their members: a route added with no protocol word stands at protocol 3,
    // and one through a gateway at scope 0.
    let policy7 = "type 1 dst 10.8.0.0/16 gateway 10.0.1.1 dev ens6 table 7 protocol 3 scope 0";
    let beyond8 = "type 1 dst 10.9.0.0/16 gateway 10.0.1.1 dev ens6 table 8 protocol 3 scope 0";
    let json = |route: &str| format!("[{OWN4},{route},{LOCAL4}]\n");
    type Row<'a> = (&'a str, &'a str, String, &'a str, EniClass, EniClass);
    let rows: [Row<'_>; 13] = [
        (
            "an element with no destination",
            fake_routes4::ROUTES4,
            json(
                r#"{"type":"1","dev":"ens6","table":"254","protocol":"3","scope":"0","flags":[]}"#,
            ),
            "routes",
            short(&[]),
            short(&[]),
        ),
        (
            "a route of one table read whole",
            ROUTES,
            format!("{OWN}{policy}\n"),
            "routes",
            whole(&[]),
            whole(&[policy7]),
        ),
        (
            "a route of a table on each side of a route with a program's annotation",
            ROUTES,
            format!("{OWN}{policy}\n10.7.0.0/16 encap bpf in \"prog x\"\n{beyond}\n"),
            "routes",
            short(&[]),
            short(&[policy7, beyond8]),
        ),
        (
            "a route with a program's annotation",
            ROUTES,
            format!("{OWN}10.7.0.0/16 encap bpf in \"prog x\"\n"),
            "routes",
            short(&[]),
            short(&[]),
        ),
        (
            "a multipath route of the device",
            ROUTES,
            format!("{OWN}default proto static \\\tnexthop via 10.0.1.1 dev ens6 weight 1\n"),
            "routes",
            short(&[]),
            short(&[]),
        ),
        (
            "an element that is no object",
            fake_routes4::ROUTES4,
            json(r#""nexthop via 10.0.1.1 dev ens6 weight 1""#),
            "routes",
            short(&[]),
            short(&[]),
        ),
        (
            "a source that holds whitespace outside ASCII",
            fake_routes4::ROUTES4,
            json(concat!(
                r#"{"type":"1","dst":"10.7.0.0/16","dev":"ens6","table":"254","protocol":"3","#,
                r#""scope":"253","prefsrc":"10.0.1.5"#,
                "\u{a0}",
                r#"b","flags":[]}"#
            )),
            "routes",
            short(&[]),
            short(&[]),
        ),
        (
            "an action table of an encapsulation",
            ROUTES,
            format!("{OWN}10.7.0.0/16 encap seg6local action End.T table 100 metric 5\n"),
            "routes",
            whole(&[]),
            whole(&[]),
        ),
        (
            "an object route with no device",
            ROUTES,
            format!("{OWN}default nhid 5 via 10.0.1.1\n"),
            "routes",
            short(&[]),
            short(&[]),
        ),
        (
            "a device-less object route with no device",
            ROUTES,
            format!("{OWN}blackhole 10.6.0.0/16 nhid 9\n"),
            "routes",
            short(&[]),
            short(&[]),
        ),
        (
            "a plain device-less route",
            ROUTES,
            format!("{OWN}blackhole 10.6.0.0/16\n"),
            "",
            whole(&[]),
            whole(&[]),
        ),
        (
            "a route of the complete listing with no device",
            COMPLETE,
            format!("{LOCAL_COPY}10.5.0.0/16 nhid 5 via 10.0.0.9\n"),
            "routes",
            short(&[]),
            short(&[]),
        ),
        (
            "a policy route in the complete listing alone",
            COMPLETE,
            format!("{LOCAL_COPY}{} dev ens6\n", policy),
            "routes",
            short(&[]),
            short(&[policy7]),
        ),
    ];
    for (name, command, output, refusal, defaults, tables) in rows {
        let fixture = Fixture::new(512);
        let kernel = fake_routes4::kernel(&fixture.host);
        set(&kernel, command, Some(output));
        let (state, classes) = read(&fixture, &kernel);
        let expected = match refusal {
            "" => Ok(()),
            refusal => Err(EniError::Unverifiable(refusal)),
        };
        assert_eq!(state, expected, "{name}");
        assert_eq!(
            (&classes.defaults, &classes.tables),
            (&defaults, &tables),
            "{name}"
        );
        assert_eq!(classes.rules, whole(&[]), "{name}");
    }
}

pub(super) fn with_ipv6() -> (Fixture, FakeKernel) {
    let fixture = Fixture::new(512);
    let kernel = fake_routes4::kernel(&fixture.host);
    fixture.file("proc/thread-self/net/if_inet6", LINK_LOCAL6);
    kernel.routes6.replace(listed6(&[]));
    (fixture, kernel)
}

#[test]
fn a_listing_that_shows_no_table_leaves_the_route_classes_unread() {
    let fixture = Fixture::new(512);
    let kernel = fake_routes4::kernel(&fixture.host);
    set(
        &kernel,
        ROUTES,
        Some(format!("{OWN}default via 10.0.1.1 metric 513\n")),
    );
    set(&kernel, COMPLETE, Some(String::new()));
    set(&kernel, RULES, Some(format!("{HOST_RULES}{POLICY_RULE}")));
    let (state, classes) = read(&fixture, &kernel);
    assert_eq!(state, Err(EniError::Unverifiable("rules")));
    assert_eq!(
        classes,
        EniClasses {
            defaults: short(&[]),
            tables: short(&[]),
            rules: whole(&["32765: from 10.0.1.5 lookup 10001"]),
        },
        "an IPv4 listing of one table"
    );
    let (fixture, kernel) = with_ipv6();
    kernel.routes6.replace(vec![
        Route::link_local("ens6"),
        Route::to("default").via("fe80::1").dev("ens6"),
    ]);
    let (state, classes) = read(&fixture, &kernel);
    assert_eq!(state, Err(EniError::Unverifiable("routes")));
    assert_eq!(
        (&classes.defaults, &classes.tables, &classes.rules),
        (&short(&[]), &short(&[]), &whole(&[])),
        "an IPv6 listing of main-table routes alone in a namespace with an IPv6 address"
    );
}

/// The IPv4 routes and the printed IPv4 rules are listed by two programs,
/// so a run of one that fails leaves the classes short that it feeds and
/// the other's whole: the route classes behind a failed route listing,
/// and the rules behind a failed rule listing. The IPv6 entries stand in
/// both.
#[test]
fn a_failed_ipv4_run_keeps_the_ipv6_entries_and_leaves_its_own_classes_short() {
    let default6 = "type 1 dst default gateway fe80::1 dev ens6 table 254 protocol 9 scope 0 \
                    metric 1024 pref medium";
    let rule6 = "priority 32765 src fe80::811:22ff:fe33:4455 table 7 protocol 3";
    for (failed, expected) in [
        (
            ROUTES,
            EniClasses {
                defaults: short(&[default6]),
                tables: short(&[]),
                rules: whole(&[rule6]),
            },
        ),
        (
            RULES,
            EniClasses {
                defaults: whole(&[default6]),
                tables: whole(&[]),
                rules: short(&[rule6]),
            },
        ),
    ] {
        let (fixture, kernel) = with_ipv6();
        let route6 = Route::to("default").via("fe80::1").dev("ens6").protocol(9);
        set(&kernel, failed, None);
        kernel.routes6.replace(listed6(&[route6]));
        kernel.rules6.replace(vec![
            Rule::lookup(0, 255).protocol(2),
            Rule::lookup(32765, 7).from(ADDRESS6, None),
        ]);
        let (state, classes) = read(&fixture, &kernel);
        assert_eq!(state, Err(EniError::Unverifiable("ip")), "{failed}");
        assert_eq!(classes, expected, "{failed}");
    }
}

#[test]
fn a_capture_whose_closing_counter_moved_hands_out_no_class() {
    let rows = [
        (
            format!("{MAIN}{POLICY}{LOCAL}"),
            Err(EniError::Unverifiable("routes")),
        ),
        (format!("{OWN}{LOCAL}"), Err(EniError::Unverifiable("name"))),
    ];
    for (routes, expected) in rows {
        for closing in [Some("7066\n"), Some("no number\n"), None] {
            let fixture = Fixture::new(512);
            let kernel = fake_routes4::kernel(&fixture.host);
            set(&kernel, ROUTES, Some(routes.clone()));
            let counter = fixture.host.sys.join("kernel/uevent_seqnum");
            let moved = Box::new(move || match closing {
                Some(text) => std::fs::write(&counter, text).unwrap(),
                None => std::fs::remove_file(&counter).unwrap(),
            });
            kernel
                .during_run
                .replace(Some((fake_routes4::ROUTES4.into(), moved)));
            let (state, classes) = read(&fixture, &kernel);
            assert_eq!(state, expected, "{closing:?}");
            assert!(kernel.during_run.borrow().is_none(), "premise: {closing:?}");
            assert_eq!(classes, EniClasses::default(), "{expected:?} {closing:?}");
        }
    }
}

#[test]
fn a_rule_is_listed_for_each_word_the_capture_refuses_it_for() {
    for rule in [
        "32765: from all lookup ens6",
        "32765: from all iif ens6 lookup 7",
        "32765: from all to 10.0.1.5/32 lookup 7",
        "32765: from all lookup 7 proto ens6",
    ] {
        let fixture = Fixture::new(512);
        let kernel = fake_routes4::kernel(&fixture.host);
        set(
            &kernel,
            RULES,
            Some(format!("{HOST_RULES}{}\n", rule.replacen(' ', "\t", 1))),
        );
        let (state, classes) = read(&fixture, &kernel);
        assert_eq!(state, Err(EniError::Unverifiable("rules")), "{rule}");
        assert_eq!(classes.rules, whole(&[rule]), "{rule}");
    }
    let (fixture, kernel) = with_ipv6();
    let sourced = Rule::lookup(32765, 7).from(ADDRESS6, None);
    kernel.rules6.replace(vec![sourced]);
    let (state, classes) = read(&fixture, &kernel);
    assert_eq!(state, Err(EniError::Unverifiable("rules")));
    let rule6 = "priority 32765 src fe80::811:22ff:fe33:4455 table 7 protocol 3";
    assert_eq!(classes.rules, whole(&[rule6]));
}

#[test]
fn an_ipv6_line_the_reader_cannot_place_leaves_its_own_classes_short() {
    let policy6 = "type 1 dst 2001:db8::/64 dev ens6 table 10001 protocol 4 scope 0 metric 1024 \
                   pref medium";
    let policy = Route::to("2001:db8::/64")
        .dev("ens6")
        .table(10001)
        .protocol(4);
    let hops = Route::to("default")
        .protocol(4)
        .metric(5)
        .hop(Hop::on("ens6").via("fe80::1"));
    let route_listing = |more: &[Route]| fake_routes::json(&listed6(more));
    let rule_listing = fake_routes::rules_json(&fake_routes::host_rules());
    let one = fake_links::addressed(&fake_links::ens6(), &[fake_links::ens6_address()]);
    let object = one
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix("]\n"))
        .expect("one array and a newline");
    type Row<'a> = (&'a str, &'a str, String, &'a str, bool, bool);
    let rows: [Row<'_>; 7] = [
        (
            "an element of the route listing that is no object",
            READ6[1],
            route_listing(&[]).replace("}]\n", "},\"words of a text\"]\n"),
            "routes",
            false,
            true,
        ),
        (
            "a route whose device no link of the link listing carries",
            READ6[1],
            route_listing(&[Route::to("2001:db8::/64").via("fe80::1").dev("ens9")]),
            "routes",
            false,
            true,
        ),
        (
            "a protocol by a name that holds whitespace outside ASCII",
            READ6[1],
            route_listing(&[Route::to("2001:db8::/64").dev("ens6").metric(5)])
                .replace("\"protocol\":\"3\"", "\"protocol\":\"a\u{a0}b\""),
            "routes",
            false,
            true,
        ),
        (
            "the device's object twice in the address listing",
            DEVICE,
            format!("[{object},{object}]\n"),
            "ip",
            false,
            false,
        ),
        (
            "a rule that no priority leads",
            READ6[2],
            rule_listing.replace(
                "}]\n",
                "},{\"src\":\"all\",\"iif\":\"x\",\"table\":\"7\",\"protocol\":\"3\"}]\n",
            ),
            "rules",
            true,
            false,
        ),
        (
            "a policy route of the device",
            READ6[1],
            route_listing(&[policy]),
            "routes",
            true,
            true,
        ),
        (
            "a multipath route with a hop on the device",
            READ6[1],
            route_listing(&[hops]),
            "routes",
            false,
            true,
        ),
    ];
    for (name, command, output, refusal, routes, rules) in rows {
        let (fixture, kernel) = with_ipv6();
        let policy_row = name == "a policy route of the device";
        set(&kernel, command, Some(output));
        let (state, classes) = read(&fixture, &kernel);
        assert_eq!(state, Err(EniError::Unverifiable(refusal)), "{name}");
        assert_eq!(
            (
                classes.defaults.whole,
                classes.tables.whole,
                classes.rules.whole
            ),
            (routes, routes, rules),
            "{name}: {classes:?}"
        );
        if policy_row {
            assert_eq!(classes.tables, whole(&[policy6]), "{name}");
        }
        if command == DEVICE {
            assert!(classes.rules.listed.is_empty(), "{name}: {classes:?}");
        }
    }
}

#[track_caller]
fn assert_reads_alone(binder: &super::binder::Binder<FakeKernel>) {
    assert!(untouched(binder), "a driver write ran");
    assert!(neighbors_untouched(binder), "a solicitation ran");
    let runs = binder.kernel.runs.borrow();
    let listing = |run: &String| {
        let words: Vec<&str> = run.split(' ').collect();
        let object = (words.iter()).position(|word| !word.starts_with('-') && *word != "ip");
        run == fake_links::VERSION || object.is_some_and(|at| words.get(at + 1) == Some(&"show"))
    };
    assert!(
        !runs.is_empty() && runs.iter().all(listing),
        "a command other than a listing ran: {runs:?}"
    );
}

#[test]
fn management_over_a_route_to_0_0_0_0_that_is_no_default_route_lists_no_default() {
    let fixture = Fixture::new(4096);
    let half = "ens6\t00000000\t0101000A\t0003\t0\t0\t5\t00000080\t0\t0\t0\n";
    fixture.file(
        "proc/thread-self/net/route",
        &format!("{ROUTE_TABLE}{half}"),
    );
    let binder = new_binder(&fixture);
    let own = format!("{OWN}0.0.0.0/1 via 10.0.1.1 metric 5\n{LOCAL}");
    set(&binder.kernel, ROUTES, Some(own));
    let metadata = FakeMetadata::new();
    let manifest = Fixture::manifest_of(&binder.host);
    let (bound, _, classes, _) = binder.bind_listed(&eni_bind(&metadata, &manifest));
    assert!(
        matches!(bound, Err(BindError::Eni(EniError::Management))),
        "{bound:?}"
    );
    assert_eq!(
        (&classes.defaults, &classes.tables, &classes.rules),
        (&whole(&[]), &whole(&[]), &whole(&[]))
    );
    assert!(!fixture.state_dir().join("mappings").exists());
    assert_reads_alone(&binder);
}

#[test]
fn ipv6_routes_in_a_namespace_with_no_ipv6_address_need_their_table_witness() {
    let default6 = Route::to("default").via("fe80::1").dev("ens6").metric(5);
    let tables = Err(EniError::Unverifiable("tables"));
    let rows = [
        (
            "a route of the main table alone",
            "",
            vec![default6],
            Err(EniError::Unverifiable("routes")),
        ),
        ("no route and no address", "", Vec::new(), Ok(())),
        (
            "no route beside an address",
            LINK_LOCAL6,
            Vec::new(),
            tables,
        ),
    ];
    for (name, inet6, routes6, refusal) in rows {
        let fixture = Fixture::new(512);
        let kernel = fake_routes4::kernel(&fixture.host);
        fixture.file("proc/thread-self/net/if_inet6", inet6);
        // The fixture's namespace holds two tables with no route, the main one and the local one, and
        // its kernel lists one root entry for each and nothing else.
        fixture.file("proc/thread-self/net/ipv6_route", &ROOT6.repeat(2));
        kernel.routes6.replace(routes6);
        let (state, classes) = read(&fixture, &kernel);
        assert_eq!(state, refusal, "{name}");
        assert_eq!(
            (&classes.defaults, &classes.tables),
            (&short(&[]), &short(&[])),
            "{name}: {classes:?}"
        );
    }
}

#[test]
fn a_name_that_another_device_took_ahead_of_the_capture_hands_out_no_class() {
    let fixture = Fixture::new(4096);
    fixture.file(
        "proc/thread-self/net/route",
        &format!("{ROUTE_TABLE}{ENS6_DEFAULT}"),
    );
    let binder = new_binder(&fixture);
    set(
        &binder.kernel,
        ROUTES,
        Some(format!("{MAIN}{POLICY}{LOCAL}")),
    );
    set(
        &binder.kernel,
        RULES,
        Some(format!("{HOST_RULES}{POLICY_RULE}")),
    );
    let metadata = FakeMetadata::new();
    let manifest = Fixture::manifest_of(&binder.host);
    let request = eni_bind(&metadata, &manifest);
    let (bound, _, classes, _) = binder.bind_listed(&request);
    assert!(
        matches!(bound, Err(BindError::Eni(EniError::Management))),
        "{bound:?}"
    );
    assert_eq!(
        classes.rules,
        listed(&["32765: from 10.0.1.5 lookup 10001"]),
        "premise: the interface's own listings are handed out"
    );
    let address = fixture.host.sys.join("class/net/ens6/address");
    let taken = address.clone();
    let ahead = super::replay_control::ahead_of("captureRead", move || {
        std::fs::write(&taken, "0a:11:22:33:44:99\n").unwrap();
    });
    let (bound, _, classes, _) = binder.bind_listed(&request);
    drop(ahead);
    assert_eq!(
        std::fs::read_to_string(&address).unwrap(),
        "0a:11:22:33:44:99\n",
        "premise: the name changed hands ahead of the capture's first read"
    );
    assert!(
        matches!(bound, Err(BindError::Eni(EniError::Management))),
        "the refusal stays: {bound:?}"
    );
    assert_eq!(classes, EniClasses::default());
    assert!(!fixture.state_dir().join("mappings").exists());
    assert_reads_alone(&binder);
}

#[test]
fn the_capture_keeps_its_listings_only_while_the_name_carries_the_mac_it_was_found_by() {
    let found = super::eni::parse_mac(ENI_MAC).unwrap();
    let other = [0x0a, 0x11, 0x22, 0x33, 0x44, 0x99];
    let rule = listed(&["32765: from 10.0.1.5 lookup 10001"]);
    type Row<'a> = (&'a str, Option<[u8; 6]>, Option<&'a str>, bool);
    let rows: [Row<'_>; 5] = [
        (
            "a capture given no MAC",
            None,
            Some("0a:11:22:33:44:99\n"),
            true,
        ),
        (
            "the MAC the name carries",
            Some(found),
            Some("0A:11:22:33:44:55\n"),
            true,
        ),
        (
            "another MAC than the name carries",
            Some(other),
            Some("0a:11:22:33:44:55\n"),
            false,
        ),
        (
            "an address that is no MAC",
            Some(found),
            Some("0a:11:22:33:44\n"),
            false,
        ),
        ("no address to read", Some(found), None, false),
    ];
    for (name, carried, address, kept) in rows {
        let fixture = Fixture::new(512);
        let kernel = fake_routes4::kernel(&fixture.host);
        set(&kernel, RULES, Some(format!("{HOST_RULES}{POLICY_RULE}")));
        let entry = fixture.host.sys.join("class/net/ens6/address");
        match address {
            Some(text) => std::fs::write(&entry, text).unwrap(),
            None => std::fs::remove_file(&entry).unwrap(),
        }
        let (state, listings) = (fixture.host).net_state_listed(&kernel, None, "ens6", carried);
        assert_eq!(
            state.map(drop),
            Err(EniError::Unverifiable("rules")),
            "the capture's answer stays: {name}"
        );
        let classes = listings.classes();
        match kept {
            true => assert_eq!(classes.rules, rule, "{name}"),
            false => assert_eq!(classes, EniClasses::default(), "{name}"),
        }
    }
}

/// The ENI as an address listing shows it under the alias `x altname foo`,
/// with the alternative name `enp0s6` and `last` behind it.
fn aliased(last: &str) -> fake_links::Link {
    fake_links::ens6()
        .alias("x altname foo")
        .altname("enp0s6")
        .altname(last)
}

#[test]
fn a_name_is_an_altname_field_s_and_a_word_ends_at_ascii_white_space() {
    let rows = [
        (
            "an altname ahead of another field",
            "32765:\tfrom all iif enp0s6 lookup 7",
            "enp0s6",
            true,
        ),
        (
            "the line's last altname",
            "32765:\tfrom all iif eni0 lookup 7",
            "eni0",
            true,
        ),
        (
            "a word behind `altname` inside the alias",
            "32765:\tfrom all iif foo lookup 7",
            "foo",
            false,
        ),
        (
            "a device name that holds the interface's name ahead of a no-break space",
            "32765:\tfrom all iif ens6\u{a0}x lookup 7",
            "ens6\u{a0}x",
            false,
        ),
    ];
    for (name, rule, device, names) in rows {
        for family in [RULES, READ6[2]] {
            let (fixture, kernel) = with_ipv6();
            fake_links::script_addresses(&kernel, &aliased("eni0"), &[fake_links::ens6_address()]);
            let expected = match family == RULES {
                true => {
                    set(&kernel, RULES, Some(format!("{HOST_RULES}{rule}\n")));
                    // A rule that names no name of the ENI selects by a device the host holds: a
                    // name that no link held would refuse the capture for the rule's attachment.
                    if !names {
                        fixture.netdev(device, "0000:00:09.0", "0a:00:00:00:00:09", 0x1003);
                    }
                    rule.replacen('\t', " ", 1)
                }
                false => {
                    let rule6 = Rule::lookup(32765, 7).iif(device);
                    kernel.rules6.borrow_mut().push(rule6);
                    format!("priority 32765 src all iif {device} table 7 protocol 3")
                }
            };
            let (state, classes) = read(&fixture, &kernel);
            let listed: Vec<&str> = classes.rules.listed.iter().map(String::as_str).collect();
            match names {
                true => {
                    assert_eq!(
                        state,
                        Err(EniError::Unverifiable("rules")),
                        "{name}, {family}"
                    );
                    assert_eq!(listed, [expected], "{name}, {family}");
                }
                false => {
                    assert_eq!(state, Ok(()), "{name}, {family}");
                    assert_eq!(classes.rules, whole(&[]), "{name}, {family}");
                }
            }
        }
    }
}

#[test]
fn a_link_read_twice_gives_the_rules_class_no_name() {
    let (fixture, kernel) = with_ipv6();
    let object = |name: &str| {
        let link = fake_links::ens6().altname(name);
        let listing = fake_links::addressed(&link, &[fake_links::ens6_address()]);
        listing.trim_end()[1..listing.trim_end().len() - 1].to_owned()
    };
    set(
        &kernel,
        DEVICE,
        Some(format!("[{},{}]\n", object("enp0s6"), object("eni0"))),
    );
    kernel.rules6.replace(vec![
        Rule::lookup(0, 255).protocol(2),
        Rule::lookup(32764, 7).iif("enp0s6"),
        Rule::lookup(32765, 7).iif("eni0"),
        Rule::lookup(32766, 254).protocol(2),
    ]);
    let (state, classes) = read(&fixture, &kernel);
    assert_eq!(state, Err(EniError::Unverifiable("ip")));
    assert_eq!(classes.rules, short(&[]), "{classes:?}");
}

#[test]
fn a_capture_that_kept_one_of_its_two_listings_hands_out_no_class_behind_a_moved_counter() {
    let default6 = Route::to("default").via("fe80::1").dev("ens6").protocol(9);
    for failed in [fake_routes4::ROUTES4, READ6[2]] {
        for moved in [false, true] {
            let (fixture, kernel) = with_ipv6();
            let routes6 = listed6(std::slice::from_ref(&default6));
            kernel.routes6.replace(routes6);
            set(&kernel, RULES, Some(format!("{HOST_RULES}{POLICY_RULE}")));
            set(&kernel, failed, None);
            if moved {
                let counter = fixture.host.sys.join("kernel/uevent_seqnum");
                let act = Box::new(move || std::fs::write(&counter, "7066\n").unwrap());
                kernel.during_run.replace(Some((failed.into(), act)));
            }
            let (state, classes) = read(&fixture, &kernel);
            assert_eq!(
                state,
                Err(EniError::Unverifiable("ip")),
                "{failed}, moved {moved}"
            );
            assert_eq!(
                classes == EniClasses::default(),
                moved,
                "{failed}, moved {moved}: {classes:?}"
            );
        }
    }
}

#[test]
fn an_altname_with_a_space_outside_ascii_is_one_name_to_the_rules() {
    let rule = "32765:\tfrom all iif en\u{2003}i0 lookup 7";
    for family in [RULES, READ6[2]] {
        let (fixture, kernel) = with_ipv6();
        let link = aliased("en\u{2003}i0");
        fake_links::script_addresses(&kernel, &link, &[fake_links::ens6_address()]);
        let expected = match family == RULES {
            true => {
                set(&kernel, RULES, Some(format!("{HOST_RULES}{rule}\n")));
                rule.replacen('\t', " ", 1)
            }
            false => {
                let rule6 = Rule::lookup(32765, 7).iif("en\u{2003}i0");
                kernel.rules6.borrow_mut().push(rule6);
                "priority 32765 src all iif en\u{2003}i0 table 7 protocol 3".to_owned()
            }
        };
        let (state, classes) = read(&fixture, &kernel);
        assert_eq!(state, Err(EniError::Unverifiable("rules")), "{family}");
        assert_eq!(classes.rules, whole(&[expected.as_str()]), "{family}");
    }
}

#[test]
fn a_capture_whose_name_carries_another_mac_behind_its_pass_hands_out_no_state() {
    let found = super::eni::parse_mac(ENI_MAC).unwrap();
    let other = [0x0a, 0x11, 0x22, 0x33, 0x44, 0x99];
    type Row<'a> = (&'a str, Option<[u8; 6]>, Option<&'a str>, bool);
    let rows: [Row<'_>; 5] = [
        (
            "a capture given no MAC",
            None,
            Some("0a:11:22:33:44:99\n"),
            true,
        ),
        (
            "the MAC the name carries",
            Some(found),
            Some("0A:11:22:33:44:55\n"),
            true,
        ),
        (
            "another MAC than the name carries",
            Some(other),
            Some("0a:11:22:33:44:55\n"),
            false,
        ),
        (
            "an address that is no MAC",
            Some(found),
            Some("0a:11:22:33:44\n"),
            false,
        ),
        ("no address to read", Some(found), None, false),
    ];
    for (name, carried, address, admitted) in rows {
        let fixture = Fixture::new(512);
        let kernel = fake_routes4::kernel(&fixture.host);
        let entry = fixture.host.sys.join("class/net/ens6/address");
        match address {
            Some(text) => std::fs::write(&entry, text).unwrap(),
            None => std::fs::remove_file(&entry).unwrap(),
        }
        let (state, listings) = (fixture.host).net_state_listed(&kernel, None, "ens6", carried);
        match admitted {
            true => assert!(state.is_ok(), "{name}: {state:?}"),
            false => {
                assert_eq!(state, Err(EniError::Unverifiable("class/net")), "{name}");
                assert_eq!(listings.classes(), EniClasses::default(), "{name}");
            }
        }
    }
}

/// If `ens6` changes MAC while the IPv4 route listing runs, `net_state_listed` returns `EniClasses::default()` and an
/// `Unverifiable` error: `"rules"` if rules are refused, `"name"` otherwise if `uevent_seqnum` changes, and
/// `"class/net"` otherwise.
#[test]
fn a_name_whose_mac_changes_while_a_listing_runs_hands_out_no_state_and_no_class() {
    let carried = Some([0x0a, 0x11, 0x22, 0x33, 0x44, 0x55]);
    let rule = listed(&["32765: from 10.0.1.5 lookup 10001"]);
    let rows: [(bool, Option<bool>, Result<(), &str>); 6] = [
        (false, None, Ok(())),
        (true, None, Err("rules")),
        (false, Some(false), Err("class/net")),
        (false, Some(true), Err("name")),
        (true, Some(false), Err("rules")),
        (true, Some(true), Err("rules")),
    ];
    let mut failed = Vec::new();
    for (refused, change, expected) in rows {
        let fixture = Fixture::new(512);
        let kernel = fake_routes4::kernel(&fixture.host);
        if refused {
            set(&kernel, RULES, Some(format!("{HOST_RULES}{POLICY_RULE}")));
        }
        if let Some(counter_moves) = change {
            let entry = fixture.host.sys.join("class/net/ens6/address");
            let counter = fixture.host.sys.join("kernel/uevent_seqnum");
            let act = Box::new(move || {
                std::fs::write(&entry, "0a:11:22:33:44:99\n").unwrap();
                if counter_moves {
                    std::fs::write(&counter, "7066\n").unwrap();
                }
            });
            kernel
                .during_run
                .replace(Some((fake_routes4::ROUTES4.into(), act)));
        }
        let (state, listings) = (fixture.host).net_state_listed(&kernel, None, "ens6", carried);
        let ran = kernel.during_run.borrow().is_none();
        let (answer, classes) = (state.map(drop), listings.classes());
        let kept = match change {
            None => !refused || classes.rules == rule,
            Some(_) => classes == EniClasses::default(),
        };
        if !(ran && kept && answer == expected.map_err(EniError::Unverifiable)) {
            failed.push(format!(
                "refused {refused}, change {change:?}, ran {ran}: {answer:?} {classes:?}"
            ));
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

#[test]
fn the_capture_and_the_classes_read_the_address_line_of_an_interface_named_inet() {
    let fixture = Fixture::new(512);
    let net = fixture.host.sys.join("class/net");
    std::fs::rename(net.join("ens6"), net.join("inet")).unwrap();
    let kernel = fake_routes4::kernel(&fixture.host);
    let renamed = |text: &str| text.replace("ens6", "inet");
    let lines: Vec<(String, Option<String>)> = (kernel.outputs.borrow().iter())
        .map(|(command, output)| (renamed(command), output.as_deref().map(renamed)))
        .collect();
    let address = lines
        .iter()
        .find(|(command, _)| *command == renamed(DEVICE));
    let named = fake_links::Link::ether(6, "inet", ENI_MAC);
    let listing = fake_links::addressed(&named, &[fake_links::ens6_address().label("inet")]);
    assert_eq!(
        address.and_then(|(_, output)| output.as_deref()),
        Some(listing.as_str()),
        "premise: the address listing holds the name `inet` as its device's name, beside its \
         address's family, and as that address's label"
    );
    kernel.outputs.borrow_mut().extend(lines);
    let (state, listings) = (fixture.host).net_state_listed(&kernel, None, "inet", None);
    let none = EniClass {
        listed: Vec::new(),
        whole: true,
    };
    assert_eq!(
        (state.map(|state| state.addresses), listings.classes()),
        (
            Ok(vec!["10.0.1.5/24 brd 10.0.1.255 metric 1003".to_owned()]),
            EniClasses {
                defaults: none.clone(),
                tables: none.clone(),
                rules: none,
            }
        ),
        "(the addresses the capture records, the classes of its listings)"
    );
}

/// An empty `listed` establishes that the class has zero entries only
/// when `whole` is true.
#[test]
fn the_ipv6_classes_report_what_each_listing_supports() {
    let rule6 = "priority 32765 src all iif ens6 table 7 protocol 3";
    let route_listing = |more: &[Route]| fake_routes::json(&listed6(more));
    let nowhere = Route::to("2001:db8:2::/64").ahead(",\"nhid\":6");
    let prefix = Route::to("2001:db8:1::/64").dev("ens6");
    type Row<'a> = (&'a str, &'a str, String, &'a str, bool, Option<EniClass>);
    let rows: [Row<'_>; 6] = [
        (
            "each listing in its form",
            READ6[1],
            route_listing(&[]),
            "rules",
            true,
            Some(whole(&[rule6])),
        ),
        (
            "an IPv6 output with another count of arrays",
            READ6[1],
            "[]\n[]\n".to_owned(),
            "ip",
            false,
            Some(short(&[])),
        ),
        (
            "an element of the link listing that is no object",
            READ6[0],
            "[7]\n".to_owned(),
            "ip",
            false,
            None,
        ),
        (
            "a link that holds no name",
            READ6[0],
            "[{\"ifindex\":6}]\n".to_owned(),
            "ip",
            false,
            None,
        ),
        (
            "a route that names no device and no next hop",
            READ6[1],
            route_listing(&[nowhere]),
            "routes",
            false,
            Some(whole(&[rule6])),
        ),
        (
            "a main-table route of the device to a prefix",
            READ6[1],
            route_listing(&[prefix]),
            "routes",
            true,
            Some(whole(&[rule6])),
        ),
    ];
    for (name, command, output, refusal, routes, rules) in rows {
        let (fixture, kernel) = with_ipv6();
        let naming = Rule::lookup(32765, 7).iif("ens6");
        kernel.rules6.borrow_mut().insert(1, naming);
        set(&kernel, command, Some(output));
        let (state, classes) = read(&fixture, &kernel);
        assert_eq!(state, Err(EniError::Unverifiable(refusal)), "{name}");
        let unlisted = EniClass {
            listed: Vec::new(),
            whole: routes,
        };
        assert_eq!(
            (&classes.defaults, &classes.tables),
            (&unlisted, &unlisted),
            "{name}"
        );
        match rules {
            Some(rules) => assert_eq!(classes.rules, rules, "{name}"),
            None => assert_eq!(classes.rules.listed, [rule6], "{name}"),
        }
    }
}

/// A listed entry prints a `null` member and a negative integer by name
/// alone, a boolean as its name followed by its value, and nested values
/// in member and element order. An empty object prints nothing.
#[test]
fn a_listed_ipv6_entry_prints_each_member_in_listed_order() {
    let (fixture, kernel) = with_ipv6();
    let encap = ",\"encap\":{\"encap_type\":\"ip6\",\"id\":7,\"src\":\"::\",\"dst\":\"2001:db8::9\",\
                 \"hoplimit\":0,\"tc\":0,\"csum\":true,\"geneve_opts\":[{\"class\":258,\"type\":3,\
                 \"data\":\"0a0b\"},{\"class\":258,\"type\":4,\"data\":\"0c\"}]}";
    let policy = Route::to("2001:db8:3::/64")
        .ahead(encap)
        .dev("ens6")
        .table(7)
        .flag("linkdown")
        .flag("onlink")
        .behind(",\"expires\":-5,\"spare\":{}");
    kernel.routes6.replace(listed6(&[policy]));
    let naming = Rule::lookup(32765, 7).not().iif("ens6");
    kernel.rules6.borrow_mut().insert(1, naming);
    let (state, classes) = read(&fixture, &kernel);
    assert_eq!(state, Err(EniError::Unverifiable("routes")));
    let policy6 = "type 1 dst 2001:db8:3::/64 encap encap_type ip6 id 7 src :: dst 2001:db8::9 \
                   hoplimit 0 tc 0 csum true geneve_opts class 258 type 3 data 0a0b class 258 \
                   type 4 data 0c dev ens6 table 7 protocol 3 scope 0 metric 1024 flags linkdown \
                   onlink expires pref medium";
    assert_eq!(
        classes,
        EniClasses {
            defaults: whole(&[]),
            tables: whole(&[policy6]),
            rules: whole(&["priority 32765 not src all iif ens6 table 7 protocol 3"]),
        }
    );
}

/// IPv6 listing validation takes precedence over the `"routes"` refusal
/// for an ENI policy route.
#[test]
fn every_ipv6_row_is_held_to_its_form_before_a_route_is_judged() {
    let policy = Route::to("2001:db8:1::/64").dev("ens6").table(7);
    let policy6 =
        "type 1 dst 2001:db8:1::/64 dev ens6 table 7 protocol 3 scope 0 metric 1024 pref medium";
    let first: Vec<Route> = std::iter::once(policy).chain(listed6(&[])).collect();
    let routes = fake_routes::json(&first);
    let rules = fake_routes::rules_json(&fake_routes::host_rules());
    let no_table = "{\"type\":\"1\",\"dst\":\"2001:db8:9::/64\",\"dev\":\"ens5\",\"protocol\":\"3\",\
                    \"scope\":\"0\"}";
    let no_priority = "{\"src\":\"all\",\"table\":\"7\"}";
    let behind = |listing: &str, row: &str| {
        let longer = listing.replace("}]\n", &format!("}},{row}]\n"));
        assert_ne!(longer, listing, "premise: the listing ends with an object");
        longer
    };
    type Row<'a> = (&'a str, String, String, &'a str, EniClass, EniClass);
    let rows: [Row<'_>; 4] = [
        (
            "each row in its form",
            routes.clone(),
            rules.clone(),
            "routes",
            whole(&[policy6]),
            whole(&[]),
        ),
        (
            "another device's route without its table, behind the policy route",
            behind(&routes, no_table),
            rules.clone(),
            "tables",
            short(&[]),
            whole(&[]),
        ),
        (
            "a rule without its priority",
            routes.clone(),
            behind(&rules, no_priority),
            "rules",
            whole(&[policy6]),
            short(&[]),
        ),
        (
            "text behind the rule array",
            routes.clone(),
            format!("{}x\n", rules.trim_end()),
            "ip",
            short(&[]),
            short(&[]),
        ),
    ];
    for (name, routes, rules, refusal, tables, ruled) in rows {
        let (fixture, kernel) = with_ipv6();
        set(&kernel, READ6[1], Some(routes));
        set(&kernel, READ6[2], Some(rules));
        let (state, classes) = read(&fixture, &kernel);
        assert_eq!(state, Err(EniError::Unverifiable(refusal)), "{name}");
        let defaults = EniClass {
            listed: Vec::new(),
            whole: tables.whole,
        };
        let expected = EniClasses {
            defaults,
            tables,
            rules: ruled,
        };
        assert_eq!(classes, expected, "{name}");
    }
}
