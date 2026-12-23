use super::binder::{BindError, BindRequest, EniRequest};
use super::binder_tests::{ALLOWLISTED, PEERS, new_binder};
use super::eni::{EniClass, EniClasses, EniError};
use super::fixture::{ENI, ENS6_ADDRESS, ENS6_LINK, FakeKernel, FakeMetadata, Fixture};

const ROUTES: &str = "ip -4 -o route show table all dev ens6";
const RULES: &str = "ip -4 -o rule show";
const ADDRESSES: &str = "ip -4 -o addr show dev ens6";
const LINK6: &str = "ip -6 -o link show dev ens6";
const ROUTES6: &str = "ip -6 -o route show table all dev ens6";
const RULES6: &str = "ip -6 -o rule show";

const HOST_RULES: &str =
    "0:\tfrom all lookup local\n32766:\tfrom all lookup main\n32767:\tfrom all lookup default\n";
const MAIN: &str = "10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 513\n\
                    default via 10.0.1.1 proto dhcp src 10.0.1.5 metric 513\n";
const POLICY: &str = "default via 10.0.1.1 table 10001 proto dhcp src 10.0.1.5 metric 513\n\
                      10.0.1.0/24 table 10001 proto dhcp scope link src 10.0.1.5 metric 513\n";
const LOCAL: &str = "local 10.0.1.5 table local proto kernel scope host src 10.0.1.5\n\
                     broadcast 10.0.1.255 table local proto kernel scope link src 10.0.1.5\n";
const POLICY_RULE: &str = "32765:\tfrom 10.0.1.5 lookup 10001\n";

fn set(kernel: &FakeKernel, command: &str, output: Option<String>) {
    kernel.outputs.borrow_mut().insert(command.into(), output);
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
    let labeled = ENS6_ADDRESS.replace("dynamic ens6", "dynamic ens6:1");
    let stray = format!("{ENS6_ADDRESS}words behind a newline\n");
    let both = format!("{HOST_RULES}{POLICY_RULE}");
    let every = || Some(format!("{MAIN}{POLICY}{LOCAL}"));
    let refused = |what| Err(EniError::Unverifiable(what));
    type Row<'a> = (
        &'a str,
        Option<String>,
        &'a str,
        &'a str,
        Result<(), EniError>,
    );
    let rows: [Row<'_>; 8] = [
        (
            "every class",
            every(),
            ENS6_ADDRESS,
            &both,
            refused("routes"),
        ),
        (
            "the policy routes alone",
            Some(format!("{POLICY}{LOCAL}")),
            ENS6_ADDRESS,
            HOST_RULES,
            refused("routes"),
        ),
        (
            "the rule and the default",
            Some(format!("{MAIN}{LOCAL}")),
            ENS6_ADDRESS,
            &both,
            refused("rules"),
        ),
        (
            "the default alone",
            Some(format!("{MAIN}{LOCAL}")),
            ENS6_ADDRESS,
            HOST_RULES,
            Ok(()),
        ),
        (
            "the kernel's entries alone",
            Some(LOCAL.into()),
            ENS6_ADDRESS,
            HOST_RULES,
            Ok(()),
        ),
        ("a failed run", None, ENS6_ADDRESS, &both, refused("ip")),
        (
            "a labeled address",
            every(),
            &labeled,
            &both,
            refused("label"),
        ),
        ("a stray line", every(), &stray, &both, refused("text")),
    ];
    for (name, routes, addresses, rules, expected) in rows {
        let fixture = Fixture::new(512);
        let kernel = FakeKernel::new(&fixture.host);
        set(&kernel, ROUTES, routes);
        set(&kernel, ADDRESSES, Some(addresses.into()));
        set(&kernel, RULES, Some(rules.into()));
        let state = fixture.host.net_state(&kernel, "ens6");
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
    let every = EniClasses {
        defaults: listed(&["default via 10.0.1.1 proto dhcp src 10.0.1.5 metric 513"]),
        tables: listed(&[
            "default via 10.0.1.1 table 10001 proto dhcp src 10.0.1.5 metric 513",
            "10.0.1.0/24 table 10001 proto dhcp scope link src 10.0.1.5 metric 513",
        ]),
        rules: listed(&["32765: from 10.0.1.5 lookup 10001"]),
    };
    let (bound, _, classes) = binder.bind_listed(&request);
    assert!(
        matches!(bound, Err(BindError::Eni(EniError::Unverifiable("routes")))),
        "premise: with no default route in the kernel's route table the capture's refusal stands: {bound:?}"
    );
    assert_eq!(classes, every);
    fixture.file(
        "proc/thread-self/net/route",
        &format!("{ROUTE_TABLE}{ENS6_DEFAULT}"),
    );
    let (bound, _, classes) = binder.bind_listed(&request);
    assert!(
        matches!(bound, Err(BindError::Eni(EniError::Management))),
        "{bound:?}"
    );
    assert_eq!(classes, every);
    set(&binder.kernel, ROUTES, None);
    let (bound, _, classes) = binder.bind_listed(&request);
    assert!(
        matches!(bound, Err(BindError::Eni(EniError::Management))),
        "{bound:?}"
    );
    for class in [&classes.defaults, &classes.tables, &classes.rules] {
        assert!(unread(class), "a failed `ip` run: {classes:?}");
    }
    assert!(!fixture.state_dir().join("mappings").exists());
}

fn read(fixture: &Fixture, kernel: &FakeKernel) -> (Result<(), EniError>, EniClasses) {
    let (state, classes) = fixture.host.net_state_listed(kernel, None, "ens6");
    (state.map(drop), classes)
}

#[test]
fn a_class_reads_none_only_where_the_capture_read_its_listings_whole() {
    let none = EniClass {
        listed: Vec::new(),
        whole: true,
    };
    let fixture = Fixture::new(512);
    let kernel = FakeKernel::new(&fixture.host);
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
    set(
        &kernel,
        ROUTES,
        Some(
            "10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003\n10.5.0.0/16 via\n"
                .into(),
        ),
    );
    let (state, classes) = read(&fixture, &kernel);
    assert_eq!(state, Err(EniError::Unverifiable("routes")));
    assert!(
        unread(&classes.defaults) && unread(&classes.tables),
        "a route line the reader cannot take: {classes:?}"
    );
    assert_eq!(classes.rules, none);
    let fixture = Fixture::new(512);
    let kernel = FakeKernel::new(&fixture.host);
    set(&kernel, RULES, Some(format!("{HOST_RULES}{POLICY_RULE}")));
    set(&kernel, LINK6, None);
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
    let kernel = FakeKernel::new(&fixture.host);
    set(
        &kernel,
        LINK6,
        Some(ENS6_LINK.replace("3: ens6:", "4: ens7:")),
    );
    let (state, classes) = read(&fixture, &kernel);
    assert_eq!(state, Err(EniError::Unverifiable("ip")));
    assert_eq!(
        (&classes.defaults, &classes.tables),
        (&none, &none),
        "the route listings stand whole beside another device's link line"
    );
    assert!(
        unread(&classes.rules),
        "no link line of the device lists its altnames: {classes:?}"
    );
    for (name, addresses, refusal) in [
        (
            "a labeled address",
            ENS6_ADDRESS.replace("dynamic ens6", "dynamic ens6:1"),
            "label",
        ),
        (
            "a stray line",
            format!("{ENS6_ADDRESS}words behind a newline\n"),
            "text",
        ),
    ] {
        let fixture = Fixture::new(512);
        let kernel = FakeKernel::new(&fixture.host);
        set(&kernel, ROUTES, Some(format!("{MAIN}{POLICY}{LOCAL}")));
        set(&kernel, ADDRESSES, Some(addresses));
        let (state, classes) = read(&fixture, &kernel);
        assert_eq!(state, Err(EniError::Unverifiable(refusal)), "{name}");
        assert_eq!(classes, EniClasses::default(), "{name}");
    }
}

#[test]
fn the_ipv6_listings_and_the_altnames_feed_the_classes() {
    let fixture = Fixture::new(512);
    let kernel = FakeKernel::new(&fixture.host);
    fixture.file(
        "proc/thread-self/net/if_inet6",
        "fe80000000000000081122fffe334455 03 40 20 80     ens6\n",
    );
    let derived = "fe80::/64 proto kernel metric 256 pref medium\n\
                   local fe80::811:22ff:fe33:4455 table local proto kernel metric 0 pref medium\n\
                   multicast ff00::/8 table local proto kernel metric 256 pref medium\n";
    let default = "default via fe80::1 proto ra metric 1024 expires 1700sec pref medium";
    let policy = "2001:db8::/64 table 10001 proto static metric 1024 pref medium";
    set(
        &kernel,
        ROUTES6,
        Some(format!("{derived}{default}\n{policy}\n")),
    );
    set(
        &kernel,
        LINK6,
        Some(format!("{}\\    altname enp0s6\n", ENS6_LINK.trim_end())),
    );
    let rules6 = "0:\tfrom all lookup local\n32765:\tfrom all iif enp0s6 lookup 10001\n\
                  32766:\tfrom all lookup main\n";
    set(&kernel, RULES6, Some(rules6.into()));
    let (state, classes) = read(&fixture, &kernel);
    assert_eq!(state, Err(EniError::Unverifiable("routes")));
    assert_eq!(
        classes,
        EniClasses {
            defaults: listed(&[default]),
            tables: listed(&[policy]),
            rules: listed(&["32765: from all iif enp0s6 lookup 10001"]),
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
    let (bound, _, classes) = binder.bind_listed(&request);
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
}
