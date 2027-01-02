use super::eni::EniError;
use super::eni_classes_tests::{COMPLETE, LOCAL_COPY, OWN, ROUTES, derived6, set, with_ipv6};
use super::fake_routes::Route;
use super::fake_routes4;
use super::fixture::{FakeKernel, Fixture};

const OWN_COPY: &str = "10.0.1.0/24 dev ens6 proto kernel scope link src 10.0.1.5 metric 1003\n";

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
const IP_IF_INET6: &str = "fe80000000000000081122fffe334455 03 40 20 80     ens6\n\
    00000000000000000000000000000001 01 80 10 80       lo\n\
    fe80000000000000081122fffe334466 02 40 20 80       d1\n";
const IP_ROUTES: [&str; 2] = [
    "10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003",
    "10.9.0.0/16 via 10.0.1.1 proto static metric 20",
];

/// The IPv6 routes of the host whose IPv4 routes [`IP_COMPLETE`] lists: a blackhole route on the
/// loopback device and kernel routes for `lo`, `ens6` (the ENI), and `d1`.
fn ip_complete6() -> Vec<Route> {
    vec![
        Route::to("2001:db8:50::/48").kind(6).dev("lo"),
        Route::link_local("d1"),
        Route::link_local("ens6"),
        Route::local("::1", "lo"),
        Route::local("fe80::811:22ff:fe33:4455", "ens6"),
        Route::local("fe80::811:22ff:fe33:4466", "d1"),
        Route::multicast("d1"),
        Route::multicast("ens6"),
    ]
}

struct Shape<'a> {
    name: &'a str,
    inet6: Option<&'a str>,
    by_device: Option<String>,
    complete: Option<String>,
    routes6: Option<Vec<Route>>,
    routes: &'a [&'a str],
}

fn captured(shape: &Shape<'_>) -> Result<Vec<String>, EniError> {
    let fixture = Fixture::new(512);
    let kernel = fake_routes4::kernel(&fixture.host);
    if let Some(table) = shape.inet6 {
        fixture.file("proc/thread-self/net/if_inet6", table);
    }
    let scripted = [
        (ROUTES, shape.by_device.clone()),
        (COMPLETE, shape.complete.clone()),
    ];
    for (command, output) in scripted {
        if output.is_some() {
            set(&kernel, command, output);
        }
    }
    if let Some(routes6) = &shape.routes6 {
        kernel.routes6.replace(routes6.clone());
    }
    (fake_routes4::net_state(&fixture.host, &kernel, "ens6")).map(|state| state.routes)
}

#[test]
fn the_capture_admits_each_shape_the_fixtures_hold_and_each_listing_four_ip_builds_print() {
    let link_local = "fe80000000000000081122fffe334455 03 40 20 80     ens6\n";
    let own = [OWN.trim_end()];
    let mut own6 = derived6();
    own6.push(Route::local("::1", "lo"));
    let shapes = [
        Shape {
            name: "the fake kernel's default: the derived local entry in the complete listing alone",
            inet6: None,
            by_device: None,
            complete: None,
            routes6: None,
            routes: &own,
        },
        Shape {
            name: "a complete listing that names another device alone",
            inet6: None,
            by_device: None,
            complete: Some(
                "local 10.0.0.4 dev ens5 table local proto kernel scope host src 10.0.0.4\n".into(),
            ),
            routes6: None,
            routes: &own,
        },
        Shape {
            name: "the kernel's own IPv6 entries of the device beside the loopback's local entry",
            inet6: Some(link_local),
            by_device: None,
            complete: None,
            routes6: Some(own6),
            routes: &own,
        },
        Shape {
            name: "both IPv4 listings as ip 5.15.0 and 6.9.0 print them, beside the IPv6 routes",
            inet6: Some(IP_IF_INET6),
            by_device: Some(IP_BY_DEVICE.into()),
            complete: Some(IP_COMPLETE.into()),
            routes6: Some(ip_complete6()),
            routes: &IP_ROUTES,
        },
        Shape {
            name: "both IPv4 listings as ip 6.10.0 and 6.12.0 print them, beside the IPv6 routes",
            inet6: Some(IP_IF_INET6),
            by_device: Some(IP_BY_DEVICE_FROM_6_10.into()),
            complete: Some(IP_COMPLETE.into()),
            routes6: Some(ip_complete6()),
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
            routes6: None,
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
        let kernel = fake_routes4::kernel(&fixture.host);
        set(&kernel, ROUTES, Some(by_device.into()));
        set(&kernel, COMPLETE, Some(agreeing));
        let state = fake_routes4::net_state(&fixture.host, &kernel, "ens6");
        assert!(state.is_ok(), "premise, {name}: {state:?}");
        set(&kernel, COMPLETE, Some(alone));
        let state = fake_routes4::net_state(&fixture.host, &kernel, "ens6");
        assert_eq!(state, Err(EniError::Unverifiable("routes")), "{name}");
    }
    let fixture = Fixture::new(512);
    let kernel = fake_routes4::kernel(&fixture.host);
    let gained = "10.8.0.0/16 via 10.0.1.1";
    set(
        &kernel,
        COMPLETE,
        Some(format!("{OWN_COPY}{gained} dev ens6\n{LOCAL_COPY}")),
    );
    let first = fake_routes4::net_state(&fixture.host, &kernel, "ens6");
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

/// The capture requires each IPv6 route listed for `ens6` to match one of the three entries in
/// [`derived6`].
#[test]
fn an_ipv6_route_the_complete_listing_alone_names_under_the_device_refuses_the_capture() {
    let agreeing = [vec![Route::local("::1", "lo")], derived6()].concat();
    let with = |route: Route| [agreeing.clone(), vec![route]].concat();
    let rows = [
        (
            "one IPv6 route of the device beside the kernel's, which a read of IPv4 alone passes",
            with(Route::to("2001:db8::/64").dev("ens6").protocol(4)),
        ),
        (
            "three routes of the device and no entry of the kernel's, which a count passes",
            vec![
                Route::local("::1", "lo"),
                Route::to("2001:db8:1::/64").dev("ens6"),
                Route::to("2001:db8:2::/64").dev("ens6"),
                Route::to("2001:db8:3::/64").dev("ens6").table(7),
            ],
        ),
        (
            "a derived entry of another address under the device's name",
            with(Route::local("fe80::1", "ens6")),
        ),
    ];
    for (name, alone) in rows {
        let (fixture, kernel) = with_ipv6();
        kernel.routes6.replace(agreeing.clone());
        let state = fake_routes4::net_state(&fixture.host, &kernel, "ens6");
        assert!(state.is_ok(), "premise, {name}: {state:?}");
        kernel.routes6.replace(alone);
        let state = fake_routes4::net_state(&fixture.host, &kernel, "ens6");
        assert_eq!(state, Err(EniError::Unverifiable("routes")), "{name}");
    }
}
