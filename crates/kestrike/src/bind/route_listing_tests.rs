//! A capture's IPv6 state, held to the closed form of `listing.rs`.
//!
//! Each case captures the fixture's ENI through `Host::net_state` on a
//! host with IPv6 and scripts what the capture's IPv6 program prints: the
//! host's links, every IPv6 route of the host and the host's IPv6 rules,
//! as the JSON `ip -6 -json -details -N` prints, one array a command. The
//! fixture's ENI is `ens6` at the interface index 6 and holds the
//! link-local address `fe80::811:22ff:fe33:4455`; `ens5` at the index 5
//! is the fixture's other device, and the fixture's kernel lists a link
//! for each other device a typed route names. The case of the three
//! builds holds the read to the command lines of `READ6`, which the
//! scripts answer.

use super::eni::{EniClass, EniError, NetState};
use super::fake_links::{self, Link};
use super::fake_routes::{self, Hop, LISTED, READ6, Route, Rule};
use super::fake_routes4;
use super::fixture::{ENI_MAC, FakeKernel, Fixture};

/// The `if_inet6` line of the ENI's link-local address, and the address
/// as `ip` prints it.
const LINK_LOCAL: &str = "fe80000000000000081122fffe334455 03 40 20 80     ens6\n";
const ADDRESS: &str = "fe80::811:22ff:fe33:4455";

/// What a capture answers.
type Captured = Result<NetState, EniError>;
/// One change of a typed route.
type Change = Box<dyn Fn(Route) -> Route>;
const ROUTES: Captured = Err(EniError::Unverifiable("routes"));
const RULES: Captured = Err(EniError::Unverifiable("rules"));
const TABLES: Captured = Err(EniError::Unverifiable("tables"));
const IP: Captured = Err(EniError::Unverifiable("ip"));

/// A fixture host with IPv6 whose ENI holds its link-local address, and
/// its kernel.
fn host6() -> (Fixture, FakeKernel) {
    let fixture = Fixture::new(512);
    let kernel = fake_routes4::kernel(&fixture.host);
    fixture.file("proc/thread-self/net/if_inet6", LINK_LOCAL);
    (fixture, kernel)
}

/// The kernel's own IPv6 entries of the ENI and of the loopback device, in
/// the order the tool listed them.
fn own6() -> Vec<Route> {
    vec![
        Route::link_local("ens6"),
        Route::local("::1", "lo"),
        Route::local(ADDRESS, "ens6"),
        Route::multicast("ens6"),
    ]
}

/// What a capture answers beside the kernel's own entries and `routes`
/// behind them, with the rules a host holds until one is added.
fn captured(routes: &[Route]) -> Captured {
    let (fixture, kernel) = host6();
    let listed: Vec<Route> = own6().into_iter().chain(routes.iter().cloned()).collect();
    kernel.routes6.replace(listed);
    fixture.host.net_state(&kernel, "ens6")
}

/// What a capture answers where its IPv6 program prints `output` for the
/// command line `READ6[at]` and the fixture's own state for the other two.
fn scripted(at: usize, output: &str) -> Captured {
    let (fixture, kernel) = host6();
    kernel.routes6.replace(own6());
    let output = Some(output.to_owned());
    (kernel.outputs.borrow_mut()).insert(READ6[at].to_owned(), output);
    fixture.host.net_state(&kernel, "ens6")
}

/// The state a capture records of the fixture's ENI beside the kernel's
/// own IPv6 entries alone.
fn alone() -> NetState {
    captured(&[]).expect("premise: the fixture's ENI is captured beside the kernel's entries")
}

/// `listing` with the first `from` behind `marker` replaced by `to`:
/// one change of the one object of a listing's text that `marker` opens.
fn in_object(listing: &str, marker: &str, from: &str, to: &str) -> String {
    let at = listing.find(marker);
    let (ahead, object) = listing.split_at(at.expect("premise: the listing holds the object"));
    let changed = object.replacen(from, to, 1);
    assert_ne!(changed, object, "premise: {from} stands behind {marker}");
    format!("{ahead}{changed}")
}

/// The fixture renders a route listing and a rule listing as the tool
/// printed them: the typed entries of the kernel's own routes and of a
/// host's two rules give, byte for byte, the listings that builds of
/// iproute2 6.2.0, 6.3.0 and 6.10.0 printed.
#[test]
fn the_fixture_renders_the_listings_the_tool_printed() {
    assert_eq!(fake_routes::json(&own6()), LISTED[0]);
    assert_eq!(
        fake_routes::rules_json(&fake_routes::host_rules()),
        LISTED[1]
    );
}

/// A device whose name is the ENI's name and a space outside ASCII is
/// another device, and its link-local address is not the ENI's. The
/// kernel's table of IPv6 addresses parts its fields with ASCII white
/// space, so the name stands whole in its line. Here the ENI holds no
/// link-local address, the other device holds one with its local-table
/// entry, and a `fe80::/64` with the kernel's protocol at metric 256
/// stands on the ENI. With no link-local address the kernel keeps no such
/// entry of its own, so the capture refuses with `routes`; the same host
/// without that route is captured. A read that cut the table's lines at
/// every white space takes the other device's address as the ENI's and
/// admits the route, which a release does not replay.
#[test]
fn a_link_local_address_of_a_device_named_with_a_space_outside_ascii_is_not_the_eni_s() {
    const OTHER: &str = "ens6\u{2003}";
    let captured = |routes: &[Route]| {
        let fixture = Fixture::new(512);
        let kernel = fake_routes4::kernel(&fixture.host);
        fixture.file(
            "proc/thread-self/net/if_inet6",
            &format!("fe800000000000000000000000000009 07 40 20 80 {OTHER}\n"),
        );
        let own = [Route::local("fe80::9", OTHER), Route::multicast("ens6")];
        kernel.routes6.replace([&own[..], routes].concat());
        fixture.host.net_state(&kernel, "ens6")
    };
    let control = captured(&[]);
    assert!(
        control.is_ok(),
        "the host without the hand-made route: {control:?}"
    );
    assert_eq!(captured(&[Route::link_local("ens6")]), ROUTES);
}

/// On a host with IPv6 a capture feeds one `ip -6 -json -details -N`
/// process three listings, the host's links, every IPv6 route and the
/// IPv6 rules, in that order, and takes the route listing and the rule
/// listing that builds of iproute2 6.2.0, 6.3.0 and 6.10.0 printed for a
/// host whose one device holds a link-local address. It asks no listing
/// by device.
#[test]
fn a_capture_s_ipv6_read_of_iproute2_6_2_0_and_6_10_0_is_three_json_arrays_of_one_process() {
    let (fixture, kernel) = host6();
    for (line, output) in READ6[1..].iter().zip(LISTED) {
        let output = Some(output.to_owned());
        (kernel.outputs.borrow_mut()).insert((*line).to_owned(), output);
    }
    let state = fixture.host.net_state(&kernel, "ens6");
    assert!(state.is_ok(), "{state:?}");
    let starts = kernel.starts.borrow();
    let started: Vec<&String> = (starts.iter())
        .filter(|start| start.starts_with("ip -6"))
        .collect();
    assert_eq!(started, ["ip -6 -json -details -N -batch -"]);
    let runs = kernel.runs.borrow();
    let ipv6: Vec<usize> = (runs.iter().enumerate())
        .filter(|(_, run)| run.starts_with("ip -6"))
        .map(|(at, _)| at)
        .collect();
    let first = *ipv6.first().expect("the capture's IPv6 commands");
    assert_eq!(ipv6, [first, first + 1, first + 2], "{runs:?}");
    assert_eq!(runs[first..first + 3], READ6);
    let began: Vec<usize> = (kernel.processes.borrow().iter().copied())
        .filter(|began| (first..first + 3).contains(began))
        .collect();
    assert_eq!(began, [first], "one process read the three listings");
}

/// The program of a capture's IPv4 routes holds no batch. `ip` asks the
/// kernel for a
/// strict route listing, which walks no route's cached exceptions, only
/// for a command of its arguments, so the program is started as
/// `ip -4 -json -details -N` alone, and its two commands, each a process
/// of the system kernel's, are the complete listing of every table and,
/// behind it, that listing by the device, the check of the first. The printed
/// rule listing is the one command of `ip -4 -o`. The route dump's
/// program, `ip -4`, is not started where no route of the device holds
/// a metric. A capture whose program of the IPv4
/// routes was a batch would start it under `-batch`. The one
/// other program a capture starts under `-4` is the batch that lists the
/// links and the IPv4 rules as JSON, which lists no route.
#[test]
fn a_capture_s_ipv4_route_read_is_two_commands_of_a_program_that_holds_no_batch() {
    let (fixture, kernel) = host6();
    let state = fixture.host.net_state(&kernel, "ens6");
    assert!(state.is_ok(), "{state:?}");
    let starts = kernel.starts.borrow();
    let started: Vec<&String> = (starts.iter())
        .filter(|start| start.starts_with("ip -4"))
        .collect();
    assert_eq!(
        started,
        [
            "ip -4 -o",
            "ip -4 -json -details -N",
            "ip -4 -json -details -N -batch -"
        ]
    );
    let runs = kernel.runs.borrow();
    let ipv4: Vec<&String> = (runs.iter())
        .filter(|run| run.starts_with("ip -4"))
        .collect();
    assert_eq!(
        ipv4,
        [
            "ip -4 -o rule show",
            "ip -4 -json -details -N route show table all",
            "ip -4 -json -details -N route show table all dev ens6",
            "ip -4 -json -details -N link show",
            "ip -4 -json -details -N rule show"
        ]
    );
}

/// A name holds its text whole. A device named `nexthop`, `dev`, `metric`
/// or `table` and a program's annotation that spells a next hop on the
/// ENI are each one string of one member: a route of such a device, and a
/// route of another device whose encapsulation names such a program, are
/// no route of the ENI, and the capture records what it records beside
/// the kernel's entries alone. The same route with a next hop on the ENI
/// beside it refuses the capture, since the bind removes that route
/// whole. A read that ends a word at each space takes the word behind
/// `dev` or `nexthop` wherever it stands, and cannot tell a program's
/// annotation from the words of its route.
#[test]
fn a_name_that_spells_a_route_s_words_is_one_member_of_its_route() {
    let alone = alone();
    for name in ["nexthop", "dev", "metric", "table"] {
        let own = Route::to("2001:db8:1::/64").dev(name);
        assert_eq!(captured(&[own]), Ok(alone.clone()), "{name:?}");
        let hops = Route::to("2001:db8:2::/64")
            .hop(Hop::on(name).via("fe80::1"))
            .hop(Hop::on("ens5").via("fe80::2"));
        assert_eq!(
            captured(std::slice::from_ref(&hops)),
            Ok(alone.clone()),
            "{name:?}"
        );
        assert_eq!(captured(&[hops.hop(Hop::on("ens6"))]), ROUTES, "{name:?}");
    }
    // An annotation behind an encapsulation, as iproute2 prints one from 6.3.0 on: the name of
    // the program is one string inside the object `encap`, here with the members `vrftable` and
    // `endpoint` of a `seg6local` block beside it.
    let annotated = "\"encap\":{\"encap_type\":\"seg6local\",\"action\":\"End.BPF\",\"vrftable\":\"100\",\
                     \"endpoint\":\"audit oif dev ens6 weight 1\"}";
    let route = Route::to("2001:db8:6::/64")
        .ahead(&format!(",{annotated}"))
        .via("fe80::1")
        .dev("ens5");
    assert_eq!(captured(&[route]), Ok(alone.clone()));
    let encapsulated = |dev: &str| Hop::on(dev).ahead(&format!("{annotated},"));
    let hops = Route::to("2001:db8:6::/64")
        .hop(encapsulated("ens5"))
        .hop(Hop::on("ens5").via("fe80::1"));
    assert_eq!(captured(std::slice::from_ref(&hops)), Ok(alone));
    assert_eq!(captured(&[hops.hop(encapsulated("ens6"))]), ROUTES);
}

/// A route of the ENI is one of the kernel's own entries member for
/// member, or the capture refuses it. Each row is one of those three
/// entries with one member changed or one member more: another protocol,
/// table or metric, a gateway, a flag the kernel's entry does not carry,
/// a type of service under its number and under a name, an expiry,
/// another type, an encapsulation. The same route on another device
/// leaves the capture as it is: of a route that is not the ENI's the
/// capture reads only what decides whose route it is. The kernel's own
/// entries with the flags `linkdown` and `dead`, which a device that is
/// down carries, are admitted. The rows behind them change the listing's
/// text, since the typed fixture prints `flags` on every route and the
/// scope 0: an entry of the ENI without its `flags` member, with a flag
/// twice, or with another scope refuses, and so does the main-table
/// entry or the multicast entry under another destination; the same
/// change of another device's entry refuses nothing. A reader that asks
/// only that each member of an entry is one of the nine names, and each
/// flag one of the two, admits the entry without `flags` and the one
/// with a flag twice.
#[test]
fn a_route_of_the_device_is_one_of_the_kernel_s_entries_member_for_member() {
    let alone = alone();
    let encap =
        ",\"encap\":{\"encap_type\":\"seg6\",\"mode\":\"encap\",\"segs\":[\"2001:db8::1\"]}";
    let changed: [(&str, Change); 10] = [
        ("protocol", Box::new(|route| route.protocol(3))),
        ("table", Box::new(|route| route.table(7))),
        ("metric", Box::new(|route| route.metric(1024))),
        ("gateway", Box::new(|route| route.via("fe80::1"))),
        ("flag", Box::new(|route| route.flag("onlink"))),
        ("tos", Box::new(|route| route.ahead(",\"tos\":\"0x10\""))),
        (
            "tos name",
            Box::new(|route| route.ahead(",\"tos\":\"lowdelay\"")),
        ),
        (
            "expires",
            Box::new(|route| route.behind(",\"expires\":300")),
        ),
        ("type", Box::new(|route| route.kind(4))),
        ("encap", Box::new(|route| route.ahead(encap))),
    ];
    let entries: [&dyn Fn(&str) -> Route; 3] = [
        &Route::link_local,
        &|dev| Route::local(ADDRESS, dev),
        &Route::multicast,
    ];
    for (row, change) in &changed {
        for own in entries {
            assert_eq!(captured(&[change(own("ens6"))]), ROUTES, "{row}");
            assert_eq!(
                captured(&[change(own("ens5"))]),
                Ok(alone.clone()),
                "{row}, on another device"
            );
        }
    }
    let listing = fake_routes::json(&own6());
    let entries =
        ["fe80::/64", ADDRESS, "ff00::/8"].map(|dst| format!("\"dst\":\"{dst}\",\"dev\":\"ens6\""));
    let other = "\"dst\":\"::1\",\"dev\":\"lo\"";
    let raw = [
        ("no flags member", ",\"flags\":[]", ""),
        (
            "a flag twice",
            "\"flags\":[]",
            "\"flags\":[\"dead\",\"dead\"]",
        ),
        (
            "both flags and one of them again",
            "\"flags\":[]",
            "\"flags\":[\"dead\",\"linkdown\",\"dead\"]",
        ),
        ("another scope", "\"scope\":\"0\"", "\"scope\":\"253\""),
    ];
    for (row, from, to) in raw {
        for entry in &entries {
            let changed = in_object(&listing, entry, from, to);
            assert_eq!(scripted(1, &changed), ROUTES, "{row}: {entry}");
        }
        assert_eq!(
            scripted(1, &in_object(&listing, other, from, to)),
            Ok(alone.clone()),
            "{row}, on another device"
        );
    }
    for (entry, from, to) in [
        (&entries[0], "fe80::/64", "fe80:1::/64"),
        (&entries[2], "ff00::/8", "ff02::/16"),
    ] {
        let changed = in_object(&listing, entry, from, to);
        assert_eq!(scripted(1, &changed), ROUTES, "the destination {to}");
    }
    // The local-table entry that the capture refuses for its flags is listed in the class of the
    // device's routes outside the main table, where the kernel's own entry is passed over.
    for (from, to) in [
        (",\"flags\":[]", ""),
        ("\"flags\":[]", "\"flags\":[\"dead\",\"dead\"]"),
    ] {
        let (fixture, kernel) = host6();
        kernel.routes6.replace(own6());
        let changed = Some(in_object(&listing, &entries[1], from, to));
        (kernel.outputs.borrow_mut()).insert(READ6[1].to_owned(), changed);
        let (state, listings) = fixture.host.net_state_listed(&kernel, None, "ens6", None);
        let listed = listings.classes().tables.listed;
        let entry = format!("type 2 dst {ADDRESS} dev ens6 table 255 protocol 2 scope 0 metric 0");
        assert_eq!(state, ROUTES, "{to}");
        assert!(
            listed.len() == 1 && listed[0].starts_with(&entry),
            "the class lists the refused entry alone: {listed:?}"
        );
    }
    let (fixture, kernel) = host6();
    kernel.routes6.replace(vec![
        Route::link_local("ens6").flag("dead").flag("linkdown"),
        Route::local("::1", "lo"),
        Route::local(ADDRESS, "ens6").flag("linkdown"),
        Route::multicast("ens6").flag("dead"),
    ]);
    assert_eq!(fixture.host.net_state(&kernel, "ens6"), Ok(alone));
}

/// A route outside its row of the form refuses the capture, whichever
/// device it names and wherever it stands in the listing: as a route of
/// the ENI and as one of another device, behind the kernel's entries and
/// alone. A member the row names in another type, a number that is a
/// name, as a listing without `-N` prints a type, a protocol and a scope
/// by the tool's and the host's names, a string `encap`, the form of
/// iproute2 6.2.0, in a route and in a next hop, a next hop that is no
/// object or names no device, and an element that is no object refuse
/// with `routes`, and so does a `table` that is no number in a string. A
/// route without its `table` member, as a listing of one table prints
/// each, refuses with `tables`, beside routes of another table as well
/// and whatever else it holds: here one such route holds a string
/// `encap` too. A reader that judged a route's members in their order
/// answers `routes` for that one.
#[test]
fn a_route_outside_its_row_refuses_the_capture() {
    let members = "\"type\":\"1\",\"dst\":\"2001:db8:9::/64\",\"table\":\"254\",\"protocol\":\"3\",\
                   \"scope\":\"0\",\"metric\":1024,\"flags\":[],\"pref\":\"medium\"";
    let with = |from: &str, to: &str, dev: &str| {
        let changed = members.replace(from, to);
        assert_ne!(changed, members, "premise: {from} stands in the route");
        format!("{{{changed},\"dev\":\"{dev}\"}}")
    };
    let rows = [
        ("\"type\":\"1\"", "\"type\":1", ROUTES),
        ("\"type\":\"1\"", "\"type\":\"unicast\"", ROUTES),
        ("\"type\":\"1\",", "", ROUTES),
        ("\"dst\":\"2001:db8:9::/64\",", "", ROUTES),
        ("\"dst\":\"2001:db8:9::/64\"", "\"dst\":7", ROUTES),
        ("\"protocol\":\"3\"", "\"protocol\":\"boot\"", ROUTES),
        ("\"protocol\":\"3\"", "\"protocol\":3", ROUTES),
        ("\"protocol\":\"3\",", "", ROUTES),
        ("\"scope\":\"0\"", "\"scope\":\"global\"", ROUTES),
        ("\"scope\":\"0\",", "", ROUTES),
        ("\"metric\":1024", "\"metric\":\"1024\"", ROUTES),
        ("\"metric\":1024", "\"metric\":4294967296", ROUTES),
        ("\"flags\":[]", "\"flags\":\"\"", ROUTES),
        ("\"flags\":[]", "\"flags\":[7]", ROUTES),
        (
            "\"flags\":[]",
            "\"flags\":[],\"encap\":\"seg6\",\"mode\":\"encap\"",
            ROUTES,
        ),
        ("\"flags\":[]", "\"flags\":[],\"nexthops\":{}", ROUTES),
        ("\"flags\":[]", "\"flags\":[],\"nexthops\":[7]", ROUTES),
        (
            "\"flags\":[]",
            "\"flags\":[],\"nexthops\":[{\"gateway\":\"fe80::1\"}]",
            ROUTES,
        ),
        (
            "\"flags\":[]",
            "\"flags\":[],\"nexthops\":[{\"encap\":\"mpls\",\"dst\":\"100\",\"dev\":\"ens5\"}]",
            ROUTES,
        ),
        ("\"table\":\"254\",", "", TABLES),
        (
            "\"table\":\"254\",",
            "\"encap\":\"seg6local\",\"action\":\"End.DX6\",",
            TABLES,
        ),
        ("\"table\":\"254\"", "\"table\":254", ROUTES),
        ("\"table\":\"254\"", "\"table\":\"main\"", ROUTES),
        ("\"table\":\"254\"", "\"table\":\"0254\"", ROUTES),
    ];
    let own = fake_routes::json(&own6());
    let behind = |routes: &str| own.replace("}]\n", &format!("}},{routes}]\n"));
    for (from, to, refusal) in rows {
        for dev in ["ens6", "ens5"] {
            let route = with(from, to, dev);
            assert_eq!(scripted(1, &behind(&route)), refusal, "{route}");
            assert_eq!(scripted(1, &format!("[{route}]\n")), refusal, "{route}");
        }
    }
    for element in ["7", "[]", "null", "\"route\""] {
        assert_eq!(scripted(1, &behind(element)), ROUTES, "{element}");
    }
    // The control: the route in its row is another device's and leaves the capture as it is.
    let whole = with("\"metric\":1024", "\"metric\":1025", "ens5");
    assert_eq!(scripted(1, &behind(&whole)), Ok(alone()));
}

/// The tunnel encapsulation of a route as iproute2 6.2.0 prints it and as
/// 6.3.0 and newer print it. At 6.2.0 the member `encap` is a string and
/// the encapsulation's members stand among the route's own: another
/// device's route with a `seg6local` encapsulation refuses the capture
/// with `routes`, and one with an `mpls` encapsulation, whose label
/// stands as a second `dst` of the route's object, is outside the form
/// and refuses with `ip`. From 6.3.0 on the member is an object that
/// holds the encapsulation's members, and the same two routes leave the
/// capture as it is.
#[test]
fn an_encapsulation_as_iproute2_6_2_0_prints_it_refuses_the_capture_and_the_object_of_6_3_0_is_taken()
 {
    let route = |encap: &str| {
        format!(
            "{{\"type\":\"1\",\"dst\":\"2001:db8:9::/64\",{encap},\"dev\":\"ens5\",\
             \"table\":\"254\",\"protocol\":\"3\",\"scope\":\"0\",\"metric\":1024,\"flags\":[],\
             \"pref\":\"medium\"}}"
        )
    };
    let own = fake_routes::json(&own6());
    let behind = |route: &str| own.replace("}]\n", &format!("}},{route}]\n"));
    let rows = [
        (
            "\"encap\":\"seg6local\",\"action\":\"End.DX6\",\"nh6\":\"fc00::1\"",
            ROUTES,
        ),
        ("\"encap\":\"mpls\",\"dst\":\"100\"", IP),
        (
            "\"encap\":{\"encap_type\":\"seg6local\",\"action\":\"End.DX6\",\"nh6\":\"fc00::1\"}",
            Ok(alone()),
        ),
        (
            "\"encap\":{\"encap_type\":\"mpls\",\"dst\":\"100\"}",
            Ok(alone()),
        ),
    ];
    for (encap, answer) in rows {
        assert_eq!(scripted(1, &behind(&route(encap))), answer, "{encap}");
    }
}

/// A route's device is the one link of its name in the link listing the
/// same process printed ahead of the routes, and that link's interface
/// index decides whose route it is. Here the listing shows the ENI's
/// index under another name and the ENI's name at another index: a route
/// that names the link at the ENI's index is the ENI's and refuses the
/// capture where it is none of the kernel's entries, and a route that
/// names the ENI's name at the other index is another device's. A name
/// that no link carries, in a route and in a next hop, and a name that
/// two links carry refuse the capture, and so does a link listing outside
/// its row, with the detail `ip`.
#[test]
fn a_route_s_device_is_the_one_link_of_its_name_and_its_index_decides() {
    let links = |links: &[Link]| fake_links::json_numeric(links);
    let (lo, ens5) = (
        Link::ether(1, "lo", "00:00:00:00:00:00"),
        Link::ether(5, "ens5", "0a:00:00:00:00:01"),
    );
    let read = |listed: &str, routes: &[Route]| {
        let (fixture, kernel) = host6();
        let all: Vec<Route> = own6().into_iter().chain(routes.iter().cloned()).collect();
        kernel.routes6.replace(all);
        let listed = Some(listed.to_owned());
        (kernel.outputs.borrow_mut()).insert(READ6[0].to_owned(), listed);
        fixture.host.net_state(&kernel, "ens6")
    };
    let own = links(&[lo.clone(), ens5.clone(), Link::ether(6, "ens6", ENI_MAC)]);
    let alone = read(&own, &[]).expect("premise: the capture beside the fixture's own links");
    let other = Route::to("2001:db8:1::/64");
    assert_eq!(read(&own, &[other.clone().dev("ens5")]), Ok(alone.clone()));
    assert_eq!(read(&own, &[other.clone().dev("ens6")]), ROUTES);
    // The ENI's index under the name `moved`, and the ENI's name at the index 9.
    let renamed = links(&[
        lo.clone(),
        ens5.clone(),
        Link::ether(6, "moved", ENI_MAC),
        Link::ether(9, "ens6", "0a:00:00:00:00:09"),
    ]);
    assert_eq!(read(&renamed, &[other.clone().dev("moved")]), ROUTES);
    let hops = other.clone().hop(Hop::on("moved")).hop(Hop::on("ens5"));
    assert_eq!(read(&renamed, &[hops]), ROUTES);
    // Under those links the kernel's entries the listing names by `ens6` are the entries of the
    // device at the index 9, and so is this route.
    assert!(read(&renamed, &[other.clone().dev("ens6")]).is_ok());
    let unlisted = links(&[lo.clone(), Link::ether(6, "ens6", ENI_MAC)]);
    assert_eq!(read(&unlisted, &[other.clone().dev("ens5")]), ROUTES);
    let hops = other.clone().hop(Hop::on("lo")).hop(Hop::on("ens5"));
    assert_eq!(read(&unlisted, &[hops]), ROUTES);
    let twice = links(&[
        lo.clone(),
        ens5.clone(),
        Link::ether(6, "ens6", ENI_MAC),
        Link::ether(7, "ens5", "0a:00:00:00:00:07"),
    ]);
    assert_eq!(read(&twice, &[other.clone().dev("ens5")]), ROUTES);
    assert_eq!(
        read(&twice, &[]),
        Ok(alone),
        "no route names the name two links carry"
    );
    let outside = [
        "[7]\n",
        "[{\"ifindex\":6}]\n",
        "[{\"ifindex\":6,\"ifname\":\"ens6\"},{\"ifindex\":6,\"ifname\":\"ens5\"}]\n",
        "{}\n",
        "",
    ];
    for listed in outside {
        assert_eq!(read(listed, &[]), IP, "{listed:?}");
    }
}

/// What a capture answers, with the class of rules a bind prints behind
/// it, where the IPv6 program's link listing is `links` and the host's
/// IPv6 rules are the two it holds until one is added and `rules` behind
/// them. The device's address listing stays the fixture's own.
fn listed_beside(links: &[Link], rules: &[Rule]) -> (Captured, EniClass) {
    let (fixture, kernel) = host6();
    kernel.routes6.replace(own6());
    let listed = Some(fake_links::json_numeric(links));
    (kernel.outputs.borrow_mut()).insert(READ6[0].to_owned(), listed);
    let all: Vec<Rule> = (fake_routes::host_rules().into_iter())
        .chain(rules.iter().cloned())
        .collect();
    kernel.rules6.replace(all);
    let (state, listings) = fixture.host.net_state_listed(&kernel, None, "ens6", None);
    (state, listings.classes().rules)
}

/// An IPv6 rule names the ENI where it selects by a name that the link at
/// the ENI's index holds in the link listing of the rules' own process,
/// beside the names of the device's address listing. The two listings are
/// two processes, and an alternative name the device gains between them
/// stands in one alone. Here the IPv6 program's link listing gives the
/// ENI the alternative name `late` and the address listing gives it none:
/// a rule that selects by `late`, as `iif` and as `oif`, refuses the
/// capture with `rules` and stands in the class of rules a bind prints.
/// The same rule beside a link listing that gives the name to another
/// device refuses nothing. Beside a link listing that gives the name to no
/// device the rule is attached to a name that left its device, which may
/// be the ENI: it refuses with `rules` as well and stands in that class,
/// unless the kernel marks it as detached. A read that holds a rule
/// against the names of the address listing alone admits the rule in the
/// first row, and one that holds it against the ENI's names alone admits
/// it beside the listing that gives the name to no device.
#[test]
fn an_ipv6_rule_names_the_device_by_a_name_of_its_link_in_the_rules_own_process() {
    let (lo, ens5) = (
        Link::ether(1, "lo", "00:00:00:00:00:00"),
        Link::ether(5, "ens5", "0a:00:00:00:00:01"),
    );
    let plain = [lo.clone(), ens5.clone(), fake_links::ens6()];
    let named = [lo.clone(), ens5.clone(), fake_links::ens6().altname("late")];
    let other = [lo, ens5.altname("late"), fake_links::ens6()];
    let alone = listed_beside(&plain, &[]).0;
    assert!(alone.is_ok(), "premise: {alone:?}");
    for selector in ["iif", "oif"] {
        let rule = match selector {
            "iif" => Rule::lookup(32765, 7).iif("late"),
            _ => Rule::lookup(32765, 7).oif("late"),
        };
        let words = format!("priority 32765 src all {selector} late table 7 protocol 3");
        for (links, held) in [(&named, "the ENI's link"), (&plain, "no link")] {
            let (state, class) = listed_beside(links, std::slice::from_ref(&rule));
            assert_eq!(
                (state, class.listed, class.whole),
                (RULES, vec![words.clone()], true),
                "{held} holds the name: {rule:?}"
            );
        }
        let (state, class) = listed_beside(&other, std::slice::from_ref(&rule));
        assert_eq!(
            (state, class.listed, class.whole),
            (alone.clone(), vec![], true),
            "another device's link holds the name: {rule:?}"
        );
        let detached = rule.clone().detached();
        let (state, class) = listed_beside(&plain, std::slice::from_ref(&detached));
        assert_eq!(
            (state, class.listed, class.whole),
            (alone.clone(), vec![], true),
            "no link holds the name, which the kernel marks as detached: {detached:?}"
        );
    }
}

/// A link listing that holds no link at the ENI's index answers neither
/// whose route a route is nor by which names a rule selects the ENI, and
/// the capture refuses with `ip`. Here the listing lacks the ENI's index
/// and gives the ENI's name to a link at another index, so each route
/// that names `ens6` resolves to that link: a read that asks no link at
/// the index takes the ENI's routes for that device's and captures. The
/// class of rules a bind prints keeps the rule it read by the address
/// listing's names and does not count as read whole. The index decides
/// and no name: the standing case takes the ENI's index under another
/// name.
#[test]
fn a_link_listing_with_no_link_at_the_eni_s_index_refuses_the_capture() {
    let lo = Link::ether(1, "lo", "00:00:00:00:00:00");
    let elsewhere = [lo, Link::ether(9, "ens6", "0a:00:00:00:00:09")];
    let rule = Rule::lookup(32765, 7).iif("ens6");
    let (state, class) = listed_beside(&elsewhere, std::slice::from_ref(&rule));
    assert_eq!(
        (state, class.listed, class.whole),
        (
            IP,
            vec!["priority 32765 src all iif ens6 table 7 protocol 3".to_owned()],
            false
        ),
        "(the capture, the rules listed, the class read whole)"
    );
    assert_eq!(listed_beside(&elsewhere, &[]).0, IP);
}

/// A capture of the fixture's second ENI judges the IPv6 routes that name
/// it. A case that adds `ens7` puts it at the PCI slot 7, where the
/// fixture's sysfs and its link listings give it the interface index 7,
/// and the fixture's own address listing of `ens7` gives it the same
/// index. Here `ens7` holds a link-local address and the kernel's
/// entries for it: a route of `ens7` in another table refuses its capture
/// with `routes`, and the same route on `ens6`, another device to that
/// capture, refuses nothing. An address listing that gives the device
/// another index than its link takes each route of `ens7` for another
/// device's, and the capture judges none of them.
#[test]
fn a_capture_of_the_fixture_s_second_eni_judges_its_own_ipv6_routes() {
    let read = |routes: &[Route]| {
        let fixture = Fixture::new(512);
        fixture.netdev("ens7", "0000:00:07.0", "0a:77:77:77:77:77", 0x1003);
        let kernel = fake_routes4::kernel(&fixture.host);
        // The device holds no IPv4 route, and its listing by device prints none.
        let by_device = "ip -4 -o route show table all dev ens7";
        fake_routes4::script(&kernel, by_device, Some(String::new()));
        fixture.file(
            "proc/thread-self/net/if_inet6",
            "fe800000000000000000000000000007 07 40 20 80     ens7\n",
        );
        let own = [
            Route::link_local("ens7"),
            Route::local("::1", "lo"),
            Route::local("fe80::7", "ens7"),
            Route::multicast("ens7"),
        ];
        kernel.routes6.replace([&own[..], routes].concat());
        fixture.host.net_state(&kernel, "ens7")
    };
    let alone = read(&[]);
    assert!(alone.is_ok(), "premise: {alone:?}");
    let other = Route::to("2001:db8:7::/64").table(7);
    assert_eq!(read(&[other.clone().dev("ens7")]), ROUTES);
    assert_eq!(read(&[other.dev("ens6")]), alone);
}

/// On a host without IPv6 the capture feeds its IPv6 program no command,
/// and a program fed none prints nothing. The capture holds the program
/// to that: an output it prints all the same, an empty array, a line feed
/// alone or three arrays, refuses the capture with `ip`, as a failed run
/// of the program does, and none of the three classes a bind prints
/// counts as read whole. With no output the same host is captured, its
/// classes read whole, and the program was started once and fed nothing.
/// A read that takes whatever a program fed no command prints captures
/// beside each of those outputs.
#[test]
fn an_ipv6_program_fed_no_command_prints_nothing_or_the_capture_refuses() {
    let read = |printed: Option<&str>| {
        let fixture = Fixture::new(512);
        let kernel = fake_routes4::kernel(&fixture.host);
        if let Some(printed) = printed {
            let unfed = "ip -6 -json -details -N".to_owned();
            (kernel.outputs.borrow_mut()).insert(unfed, Some(printed.to_owned()));
        }
        let (state, listings) = fixture.host.net_state_listed(&kernel, None, "ens6", None);
        let classes = listings.classes();
        let of_the_program = |lines: &[String]| {
            (lines.iter())
                .filter(|line| line.starts_with("ip -6"))
                .count()
        };
        (
            state,
            [
                classes.defaults.whole,
                classes.tables.whole,
                classes.rules.whole,
            ],
            of_the_program(&kernel.starts.borrow()),
            of_the_program(&kernel.runs.borrow()),
        )
    };
    let (state, whole, started, fed) = read(None);
    assert!(state.is_ok(), "premise: {state:?}");
    assert_eq!(
        (whole, started, fed),
        ([true; 3], 1, 0),
        "(the classes read whole, the IPv6 programs started, the commands they were fed)"
    );
    for printed in ["[]\n", "\n", "[]\n[]\n[]\n"] {
        assert_eq!(
            read(Some(printed)),
            (IP, [false; 3], 1, 0),
            "(the capture, the classes read whole, the IPv6 programs started, the commands they \
             were fed) beside {printed:?}"
        );
    }
}

/// What a capture answers beside the kernel's own entries, where the
/// ENI holds the alternative names `altnames` and the host's IPv6 rules
/// are the two it holds until one is added and `rules` behind them.
fn ruled(altnames: &[&str], rules: &[Rule]) -> Captured {
    let (fixture, kernel) = host6();
    kernel.routes6.replace(own6());
    let link = (altnames.iter()).fold(fake_links::ens6(), |link, name| link.altname(name));
    fake_links::script_addresses(&kernel, &link, &[fake_links::ens6_address()]);
    let listed: Vec<Rule> = (fake_routes::host_rules().into_iter())
        .chain(rules.iter().cloned())
        .collect();
    kernel.rules6.replace(listed);
    fixture.host.net_state(&kernel, "ens6")
}

/// An IPv6 rule names the ENI where its member `iif` or `oif` is the
/// device's name or one of its alternative names, whole, or where its
/// source or its destination is the device's link-local address, and
/// each such rule refuses the capture. A name that holds the device's
/// name as one of its words, one word of an alternative name, or the
/// words of a route behind a newline is another device's name and
/// refuses nothing: the tool prints it as one string, where a read that
/// ends a word at each space takes each word for itself. A rule outside
/// its row refuses the capture with `rules`.
#[test]
fn an_ipv6_rule_names_the_device_by_a_member_held_whole() {
    let altnames = ["enp0s6", "eni 0"];
    let alone = ruled(&altnames, &[]).expect("premise: the capture beside a host's own rules");
    let rule = || Rule::lookup(32765, 7);
    let naming = [
        rule().iif("ens6"),
        rule().oif("ens6"),
        rule().not().oif("enp0s6"),
        rule().iif("eni 0"),
        rule().from(ADDRESS, None),
        rule().to(ADDRESS, None),
        rule().from("2001:db8::", Some(64)).to(ADDRESS, None),
    ];
    for rule in naming {
        assert_eq!(
            ruled(&altnames, std::slice::from_ref(&rule)),
            RULES,
            "{rule:?}"
        );
    }
    let others = [
        rule().iif("ens5"),
        rule().iif("x ens6"),
        rule().oif("ens6 x"),
        rule().iif("eni"),
        rule().oif("0"),
        rule().iif("x\nlocal ::1 dev ens6 table local"),
        rule().from("fe80::5", None),
        rule().from("fe80::", Some(64)),
    ];
    for rule in others {
        assert_eq!(
            ruled(&altnames, std::slice::from_ref(&rule)),
            Ok(alone.clone()),
            "{rule:?}"
        );
    }
    let outside = [
        "{\"src\":\"all\",\"table\":\"7\"}",
        "{\"priority\":\"32765\",\"src\":\"all\",\"table\":\"7\"}",
        "{\"priority\":4294967296,\"src\":\"all\",\"table\":\"7\"}",
        "{\"priority\":32765,\"table\":\"7\"}",
        "{\"priority\":32765,\"src\":7,\"table\":\"7\"}",
        "{\"priority\":32765,\"src\":\"all\",\"dst\":7,\"table\":\"7\"}",
        "{\"priority\":32765,\"src\":\"all\",\"iif\":7,\"table\":\"7\"}",
        "{\"priority\":32765,\"src\":\"all\",\"oif\":[\"ens5\"],\"table\":\"7\"}",
        "{\"priority\":32765,\"src\":\"all\",\"table\":7}",
        "{\"priority\":32765,\"src\":\"all\",\"table\":\"main\"}",
        "7",
        "[]",
    ];
    let own = fake_routes::rules_json(&fake_routes::host_rules());
    let behind = |rule: &str| own.replace("}]\n", &format!("}},{rule}]\n"));
    for rule in outside {
        assert_eq!(scripted(2, &behind(rule)), RULES, "{rule}");
        assert_eq!(scripted(2, &format!("[{rule}]\n")), RULES, "{rule}");
    }
    // The control: a rule in its row that selects by another device and looks no table up.
    let whole =
        "{\"priority\":32765,\"src\":\"all\",\"iif\":\"ens5\",\"l3mdev\":null,\"protocol\":\"3\"}";
    assert_eq!(scripted(2, &behind(whole)), Ok(self::alone()));
}

/// The IPv6 listing counts as of every table only where one of its routes
/// stands in another table than main, and the capture refuses with
/// `tables` where none does in a network namespace that holds an IPv6
/// address: beside routes of the main table alone, another device's and
/// the ENI's own entry there, and beside no route at all. The table
/// inside a route's encapsulation is the encapsulation's member and no
/// table of the route, and a rule's device name that spells a route of
/// the local table is no route. One route of the local table, the
/// loopback's or the ENI's own entry, or a route of another device in a
/// table of its own shows the listing to be of every table.
#[test]
fn the_ipv6_listing_is_of_every_table_where_a_route_stands_outside_the_main_table() {
    let read = |routes: &[Route], rules: &[Rule]| {
        let (fixture, kernel) = host6();
        kernel.routes6.replace(routes.to_vec());
        let listed: Vec<Rule> = (fake_routes::host_rules().into_iter())
            .chain(rules.iter().cloned())
            .collect();
        kernel.rules6.replace(listed);
        fixture.host.net_state(&kernel, "ens6").map(drop)
    };
    let named = Route::to("2001:db8:9::/64").dev("ens5");
    let encap = ",\"encap\":{\"encap_type\":\"seg6local\",\"action\":\"End.T\",\"table\":\"100\"}";
    let encapsulated = Route::to("2001:db8:a::/64").ahead(encap).dev("ens5");
    let spelled = Rule::lookup(100, 7).iif("x\nlocal ::1 dev lo table local proto kernel");
    let refused = Err(EniError::Unverifiable("tables"));
    assert_eq!(read(std::slice::from_ref(&named), &[]), refused);
    assert_eq!(
        read(&[named.clone(), Route::link_local("ens6")], &[]),
        refused
    );
    assert_eq!(read(&[named.clone(), encapsulated.clone()], &[]), refused);
    assert_eq!(
        read(std::slice::from_ref(&named), std::slice::from_ref(&spelled)),
        refused
    );
    assert_eq!(read(&[], &[]), refused);
    assert_eq!(
        read(&[named.clone(), Route::local("::1", "lo")], &[]),
        Ok(())
    );
    let own = [named.clone(), encapsulated, Route::local(ADDRESS, "ens6")];
    assert_eq!(read(&own, &[spelled]), Ok(()));
    assert_eq!(read(&[named.table(7)], &[]), Ok(()));
}

/// An output of the capture's IPv6 program outside the closed form
/// refuses the capture with `ip`, as a failed run of the program does:
/// two arrays or four where three commands were fed, text behind an
/// array, the tool's printed words, a raw control byte in a name, an
/// eighth container, and the route of iproute2 6.2.0 with an `ip6`
/// encapsulation, whose members stand beside the route's own, so that
/// `dst` stands twice in one object. Each is placed in the route listing,
/// and the first three in the rule listing as well.
#[test]
fn an_output_of_the_ipv6_program_outside_the_form_refuses_the_capture() {
    let routes = fake_routes::json(&own6());
    let rules = fake_routes::rules_json(&fake_routes::host_rules());
    let flat = "[{\"type\":\"1\",\"dst\":\"2001:db8:b::/64\",\"encap\":\"ip6\",\"id\":0,\"src\":\"::\",\
                \"dst\":\"fd00::c0a8:2dd\",\"hoplimit\":0,\"tc\":0,\"dev\":\"ens5\",\"table\":\"254\",\
                \"protocol\":\"3\",\"scope\":\"0\",\"metric\":1024,\"flags\":[],\"pref\":\"medium\"}]\n";
    let eighth = "[{\"type\":\"1\",\"dst\":\"2001:db8:c::/64\",\"table\":\"254\",\"protocol\":\"3\",\
                  \"scope\":\"0\",\"flags\":[],\"nexthops\":[{\"encap\":{\"encap_type\":\"seg6local\",\
                  \"action\":\"End.B6\",\"srh\":{\"segs\":[[]]}},\"dev\":\"ens5\",\"weight\":1,\
                  \"flags\":[]}]}]\n";
    let outside = [
        (1, String::new()),
        (1, format!("{routes}{routes}")),
        (1, format!("{}x\n", routes.trim_end())),
        (
            1,
            "fe80::/64 dev ens6 proto kernel metric 256 pref medium\n".to_owned(),
        ),
        (1, routes.replace("\"lo\"", "\"l\u{1}o\"")),
        (1, flat.to_owned()),
        (1, eighth.to_owned()),
        (2, String::new()),
        (2, format!("{rules}{rules}")),
        (2, format!("{}x\n", rules.trim_end())),
    ];
    for (at, output) in outside {
        assert_eq!(scripted(at, &output), IP, "{output:?}");
    }
    let (fixture, kernel) = host6();
    kernel.routes6.replace(own6());
    for line in READ6 {
        (kernel.outputs.borrow_mut()).insert(line.to_owned(), None);
        assert_eq!(fixture.host.net_state(&kernel, "ens6"), IP, "{line}");
        (kernel.outputs.borrow_mut()).remove(line);
    }
    assert_eq!(fixture.host.net_state(&kernel, "ens6"), Ok(alone()));
}

/// The capture accepts route listings at a depth of seven JSON containers,
/// counting the command's array. The depth limit includes containers
/// inside `encap`. The deep route's table and next hops still decide:
/// alone in the main table it yields `tables`, and with a next hop on the
/// ENI it yields `routes`. An eighth container yields `ip`.
#[test]
fn a_route_of_seven_containers_is_taken_and_one_container_more_refuses_the_capture() {
    let route = |encap: &str| {
        format!(
            "{{\"type\":\"1\",\"dst\":\"2001:db8:c::/64\",\"table\":\"7\",\"protocol\":\"3\",\
             \"scope\":\"0\",\"flags\":[],\"nexthops\":[{{\"encap\":{encap},\"dev\":\"ens5\",\
             \"weight\":1,\"flags\":[]}},{{\"gateway\":\"fe80::1\",\"dev\":\"ens5\",\"weight\":1,\
             \"flags\":[]}}]}}"
        )
    };
    let segments = route(
        "{\"encap_type\":\"seg6local\",\"action\":\"End.B6\",\
         \"srh\":{\"segs\":[\"2001:db8::2\",\"2001:db8::1\"]}}",
    );
    let options = route(
        "{\"encap_type\":\"ip6\",\"id\":7,\"src\":\"::\",\"dst\":\"2001:db8::9\",\"hoplimit\":0,\
         \"tc\":0,\"geneve_opts\":[{\"class\":258,\"type\":3,\"data\":\"0a0b\"}]}",
    );
    let rows = [
        (&segments, "\"2001:db8::1\"]", "[\"2001:db8::1\"]]"),
        (&options, "\"data\":\"0a0b\"", "\"data\":{\"hex\":\"0a0b\"}"),
    ];
    let own = fake_routes::json(&own6());
    let behind = |route: &str| own.replace("}]\n", &format!("}},{route}]\n"));
    let alone = alone();
    for (seventh, leaf, container) in rows {
        assert_eq!(
            scripted(1, &behind(seventh)),
            Ok(alone.clone()),
            "{seventh}"
        );
        let only = format!("[{seventh}]\n");
        assert_eq!(scripted(1, &only), Ok(alone.clone()), "{seventh}");
        let main = only.replace("\"table\":\"7\"", "\"table\":\"254\"");
        assert_ne!(main, only, "premise: the route stands in the table 7");
        assert_eq!(scripted(1, &main), TABLES, "{main}");
        let on_the_eni = seventh.replacen("\"dev\":\"ens5\"", "\"dev\":\"ens6\"", 1);
        assert_ne!(
            &on_the_eni, seventh,
            "premise: the encapsulated next hop names its device"
        );
        assert_eq!(scripted(1, &behind(&on_the_eni)), ROUTES, "{on_the_eni}");
        let eighth = seventh.replace(leaf, container);
        assert_ne!(&eighth, seventh, "premise: {leaf} stands in the route");
        assert_eq!(scripted(1, &behind(&eighth)), IP, "{eighth}");
    }
}

/// The capture distinguishes interface selectors from numeric rule
/// metadata that spells an ENI name: the alternative names `7` and `3`
/// equal the rule's `table` and `protocol`.
#[test]
fn an_ipv6_rule_whose_table_or_protocol_spells_a_name_of_the_device_selects_by_no_device() {
    for name in ["7", "3"] {
        let names = [name];
        let alone =
            ruled(&names, &[]).expect("premise: no IPv4 rule of the host holds the name as a word");
        let lookup = Rule::lookup(32765, 7);
        assert_eq!(
            ruled(&names, std::slice::from_ref(&lookup)),
            Ok(alone),
            "{name}"
        );
        assert_eq!(ruled(&names, &[lookup.clone().iif(name)]), RULES, "{name}");
        assert_eq!(ruled(&names, &[lookup.oif(name)]), RULES, "{name}");
    }
}
