use super::eni::EniError;
use super::eni_classes_tests::{
    COMPLETE, COMPLETE6, DERIVED6, LOCAL_COPY, OWN, ROUTES, ROUTES6, set, with_ipv6,
};
use super::fixture::{FakeKernel, Fixture, LOOPBACK6_LOCAL};

const OWN_COPY: &str = "10.0.1.0/24 dev ens6 proto kernel scope link src 10.0.1.5 metric 1003\n";
const DERIVED6_COPIES: &str = "fe80::/64 dev ens6 proto kernel metric 256 pref medium\n\
    local fe80::811:22ff:fe33:4455 dev ens6 table local proto kernel metric 0 pref medium\n\
    multicast ff00::/8 dev ens6 table local proto kernel metric 256 pref medium\n";

const IP_BY_DEVICE: &str = "10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003 \n\
    10.9.0.0/16 via 10.0.1.1 proto static metric 20 \n\
    local 10.0.1.5 table local proto kernel scope host src 10.0.1.5 \n\
    broadcast 10.0.1.255 table local proto kernel scope link src 10.0.1.5 \n";
const IP_BY_DEVICE_FROM_6_10: &str = "throw 10.52.0.0/16 table 7 \n\
    10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003 \n\
    10.9.0.0/16 via 10.0.1.1 proto static metric 20 \n\
    blackhole 10.50.0.0/16 \n\
    unreachable 10.51.0.0/16 metric 7 \n\
    local 10.0.1.5 table local proto kernel scope host src 10.0.1.5 \n\
    broadcast 10.0.1.255 table local proto kernel scope link src 10.0.1.5 \n";
const IP_COMPLETE: &str = "throw 10.52.0.0/16 table 7 \n\
    default via 10.0.0.1 dev d1 proto dhcp src 10.0.0.4 metric 100 \n\
    10.0.0.0/24 dev d1 proto kernel scope link src 10.0.0.4 \n\
    10.0.1.0/24 dev ens6 proto kernel scope link src 10.0.1.5 metric 1003 \n\
    10.9.0.0/16 via 10.0.1.1 dev ens6 proto static metric 20 \n\
    blackhole 10.50.0.0/16 \n\
    unreachable 10.51.0.0/16 metric 7 \n\
    10.61.0.0/16 \\\tnexthop via 10.0.0.1 dev d1 weight 1 \\\tnexthop via 10.0.0.2 dev d1 weight 1 \n\
    10.71.0.0/16 nhid 6 via 10.0.0.1 dev d1 \n\
    local 10.0.0.4 dev d1 table local proto kernel scope host src 10.0.0.4 \n\
    broadcast 10.0.0.255 dev d1 table local proto kernel scope link src 10.0.0.4 \n\
    local 10.0.1.5 dev ens6 table local proto kernel scope host src 10.0.1.5 \n\
    broadcast 10.0.1.255 dev ens6 table local proto kernel scope link src 10.0.1.5 \n\
    local 127.0.0.0/8 dev lo table local proto kernel scope host src 127.0.0.1 \n\
    local 127.0.0.1 dev lo table local proto kernel scope host src 127.0.0.1 \n\
    broadcast 127.255.255.255 dev lo table local proto kernel scope link src 127.0.0.1 \n";
const IP_COMPLETE6: &str = "blackhole 2001:db8:50::/48 dev lo metric 1024 pref medium\n\
    fe80::/64 dev d1 proto kernel metric 256 pref medium\n\
    fe80::/64 dev ens6 proto kernel metric 256 pref medium\n\
    local ::1 dev lo table local proto kernel metric 0 pref medium\n\
    local fe80::811:22ff:fe33:4455 dev ens6 table local proto kernel metric 0 pref medium\n\
    local fe80::811:22ff:fe33:4466 dev d1 table local proto kernel metric 0 pref medium\n\
    multicast ff00::/8 dev d1 table local proto kernel metric 256 pref medium\n\
    multicast ff00::/8 dev ens6 table local proto kernel metric 256 pref medium\n";
const IP_IF_INET6: &str = "fe80000000000000081122fffe334455 03 40 20 80     ens6\n\
    00000000000000000000000000000001 01 80 10 80       lo\n\
    fe80000000000000081122fffe334466 02 40 20 80       d1\n";
const IP_ROUTES: [&str; 2] = [
    "10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003",
    "10.9.0.0/16 via 10.0.1.1 proto static metric 20",
];

struct Shape<'a> {
    name: &'a str,
    inet6: Option<&'a str>,
    by_device: Option<String>,
    complete: Option<String>,
    by_device6: Option<&'a str>,
    complete6: Option<String>,
    routes: &'a [&'a str],
}

fn captured(shape: &Shape<'_>) -> Result<Vec<String>, EniError> {
    let fixture = Fixture::new(512);
    let kernel = FakeKernel::new(&fixture.host);
    if let Some(table) = shape.inet6 {
        fixture.file("proc/thread-self/net/if_inet6", table);
    }
    let scripted = [
        (ROUTES, shape.by_device.clone()),
        (COMPLETE, shape.complete.clone()),
        (ROUTES6, shape.by_device6.map(str::to_owned)),
        (COMPLETE6, shape.complete6.clone()),
    ];
    for (command, output) in scripted {
        if output.is_some() {
            set(&kernel, command, output);
        }
    }
    (fixture.host.net_state(&kernel, "ens6")).map(|state| state.routes)
}

#[test]
fn the_capture_admits_each_shape_the_fixtures_hold_and_each_listing_four_ip_builds_print() {
    let link_local = "fe80000000000000081122fffe334455 03 40 20 80     ens6\n";
    let own = [OWN.trim_end()];
    let shapes = [
        Shape {
            name: "the fake kernel's default: the derived local entry in the complete listing alone",
            inet6: None,
            by_device: None,
            complete: None,
            by_device6: None,
            complete6: None,
            routes: &own,
        },
        Shape {
            name: "a complete listing that names another device alone",
            inet6: None,
            by_device: None,
            complete: Some(
                "local 10.0.0.4 dev ens5 table local proto kernel scope host src 10.0.0.4\n".into(),
            ),
            by_device6: None,
            complete6: None,
            routes: &own,
        },
        Shape {
            name: "the IPv6 derived entries in the complete listing alone",
            inet6: Some(link_local),
            by_device: None,
            complete: None,
            by_device6: Some(""),
            complete6: Some(format!("{DERIVED6_COPIES}{LOOPBACK6_LOCAL}")),
            routes: &own,
        },
        Shape {
            name: "both listings as ip 5.15.0 and 6.9.0 print them",
            inet6: Some(IP_IF_INET6),
            by_device: Some(IP_BY_DEVICE.into()),
            complete: Some(IP_COMPLETE.into()),
            by_device6: Some(DERIVED6),
            complete6: Some(IP_COMPLETE6.into()),
            routes: &IP_ROUTES,
        },
        Shape {
            name: "both listings as ip 6.10.0 and 6.12.0 print them",
            inet6: Some(IP_IF_INET6),
            by_device: Some(IP_BY_DEVICE_FROM_6_10.into()),
            complete: Some(IP_COMPLETE.into()),
            by_device6: Some(DERIVED6),
            complete6: Some(IP_COMPLETE6.into()),
            routes: &IP_ROUTES,
        },
        Shape {
            name: "a state flag in the complete listing alone",
            inet6: None,
            by_device: None,
            complete: Some(format!(
                "{}{LOCAL_COPY}",
                OWN_COPY.replace('\n', " linkdown\n")
            )),
            by_device6: None,
            complete6: None,
            routes: &own,
        },
    ];
    for shape in &shapes {
        let routes = captured(shape);
        assert_eq!(
            routes
                .as_deref()
                .map(|routes| routes.iter().map(String::as_str).collect::<Vec<_>>()),
            Ok(shape.routes.to_vec()),
            "{}",
            shape.name
        );
    }
}

#[test]
fn a_route_the_complete_listing_alone_names_under_the_device_refuses_the_capture() {
    let via = "10.9.0.0/16 via 10.0.1.1";
    let both = format!("{OWN}{via}\n");
    let agreed = format!("{OWN_COPY}{via} dev ens6\n{LOCAL_COPY}");
    type Row<'a> = (&'a str, &'a str, String, String);
    let rows: [Row<'_>; 4] = [
        (
            "one route in the complete listing alone",
            OWN,
            format!("{OWN_COPY}{LOCAL_COPY}"),
            format!("{OWN_COPY}10.8.0.0/16 via 10.0.1.1 dev ens6\n{LOCAL_COPY}"),
        ),
        (
            "two routes in each listing and none in both, which a count of routes passes",
            &both,
            agreed.clone(),
            format!(
                "10.7.0.0/16 via 10.0.1.1 dev ens6\n10.8.0.0/16 dev ens6 scope link\n{LOCAL_COPY}"
            ),
        ),
        (
            "a route printed twice in the complete listing and once by device, which a set passes",
            &both,
            agreed.clone(),
            format!("{OWN_COPY}{via} dev ens6\n{via} dev ens6\n{LOCAL_COPY}"),
        ),
        (
            "one destination under another gateway, which a comparison of destinations passes",
            &both,
            agreed.clone(),
            format!("{OWN_COPY}10.9.0.0/16 via 10.0.1.9 dev ens6\n{LOCAL_COPY}"),
        ),
    ];
    for (name, by_device, agreeing, alone) in rows {
        let fixture = Fixture::new(512);
        let kernel = FakeKernel::new(&fixture.host);
        set(&kernel, ROUTES, Some(by_device.into()));
        set(&kernel, COMPLETE, Some(agreeing));
        let state = fixture.host.net_state(&kernel, "ens6");
        assert!(state.is_ok(), "premise, {name}: {state:?}");
        set(&kernel, COMPLETE, Some(alone));
        let state = fixture.host.net_state(&kernel, "ens6");
        assert_eq!(state, Err(EniError::Unverifiable("routes")), "{name}");
    }
    let fixture = Fixture::new(512);
    let kernel = FakeKernel::new(&fixture.host);
    let gained = "10.8.0.0/16 via 10.0.1.1";
    set(
        &kernel,
        COMPLETE,
        Some(format!("{OWN_COPY}{gained} dev ens6\n{LOCAL_COPY}")),
    );
    let first = fixture.host.net_state(&kernel, "ens6");
    assert_eq!(first, Err(EniError::Unverifiable("routes")));
    set(&kernel, ROUTES, Some(format!("{OWN}{gained}\n")));
    let later = fixture
        .host
        .net_state(&kernel, "ens6")
        .map(|state| state.routes);
    assert_eq!(
        later,
        Ok(vec![OWN.trim_end().to_owned(), gained.to_owned()]),
        "a later capture, whose listing by device holds the route, records it"
    );
}

#[test]
fn an_ipv6_route_the_complete_listing_alone_names_under_the_device_refuses_the_capture() {
    let agreeing = format!("{LOOPBACK6_LOCAL}{DERIVED6_COPIES}");
    let rows = [
        (
            "one IPv6 route in the complete listing alone, which a reader of IPv4 alone passes",
            format!("{agreeing}2001:db8::/64 dev ens6 proto static metric 1024 pref medium\n"),
        ),
        (
            "three IPv6 routes in each listing and none in both, which a count of routes passes",
            format!(
                "{LOOPBACK6_LOCAL}2001:db8:1::/64 dev ens6 metric 1024 pref medium\n\
                 2001:db8:2::/64 dev ens6 metric 1024 pref medium\n\
                 2001:db8:3::/64 dev ens6 table 7 metric 1024 pref medium\n"
            ),
        ),
        (
            "a derived entry of another address under the device's name",
            format!(
                "{agreeing}local fe80::1 dev ens6 table local proto kernel metric 0 pref medium\n"
            ),
        ),
    ];
    for (name, alone) in rows {
        let (fixture, kernel) = with_ipv6();
        set(&kernel, COMPLETE6, Some(agreeing.clone()));
        let state = fixture.host.net_state(&kernel, "ens6");
        assert!(state.is_ok(), "premise, {name}: {state:?}");
        set(&kernel, COMPLETE6, Some(alone));
        let state = fixture.host.net_state(&kernel, "ens6");
        assert_eq!(state, Err(EniError::Unverifiable("routes")), "{name}");
    }
}
