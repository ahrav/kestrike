//! The capture's IPv4 routes as members of the tool's JSON: the inputs
//! that a printed listing gives another reading of, and the roads by
//! which a capture could record a route that is not the device's, miss
//! one that is, or lose the lock of a metric.
//!
//! Each case scripts what the tool prints for the capture's two route
//! listings, the complete one and the one by the device, as JSON worked
//! by hand from the tool's source (`print_route` of iproute2, the same
//! text at 6.2.0 and 6.10.0), and where the case says so the printed
//! lines of the same host, which a capture of printed words would read.
//! The fixture's device is `ens6` at the interface index 6, with the
//! address 10.0.1.5/24, and `ens5` is another device of the host.

use std::fs::File;
use std::io;
use std::net::Ipv4Addr;
use std::path::Path;
use std::time::{Duration, Instant};

use super::eni::EniError;
use super::fake_links::{self, Link};
use super::fake_routes::READ4;
use super::fake_routes4::{self, ROUTES4, ROUTES4_BY, SAVED4};
use super::fixture::{ENS6_LOCAL, FakeKernel, Fixture};
use super::host::{Census, Fed, Kernel, Started};

/// The printed listings of the fixture's device and of the host.
const PRINTED_BY: &str = "ip -4 -o route show table all dev ens6";
const PRINTED: &str = "ip -4 -o route show table all";

/// The device's prefix route as a capture records it, and as the tool's
/// JSON holds it in the complete listing.
const OWN: &str = "10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003";
const OWN4: &str = r#"{"type":"1","dst":"10.0.1.0/24","dev":"ens6","table":"254","protocol":"2","scope":"253","prefsrc":"10.0.1.5","metric":1003,"flags":[]}"#;
/// The local-table entry of the device's address, which shows a listing
/// to be of every table.
const LOCAL4: &str = r#"{"type":"2","dst":"10.0.1.5","dev":"ens6","table":"255","protocol":"2","scope":"254","prefsrc":"10.0.1.5","flags":[]}"#;

/// `object`, a route of the complete listing that names the fixture's
/// device, as the listing by that device holds it: without its `dev`.
fn by(object: &str) -> String {
    let named = r#""dev":"ens6","#;
    assert!(object.contains(named), "premise: {object} names the device");
    object.replacen(named, "", 1)
}

/// Scripts `complete` as the objects of the tool's complete JSON listing
/// and `by_device` as those of its listing by the fixture's device.
fn script(kernel: &FakeKernel, complete: &[&str], by_device: &[&str]) {
    let array = |objects: &[&str]| Some(format!("[{}]\n", objects.join(",")));
    let mut outputs = kernel.outputs.borrow_mut();
    outputs.insert(ROUTES4.to_owned(), array(complete));
    outputs.insert(format!("{ROUTES4_BY}ens6"), array(by_device));
}

/// Scripts the printed listings of the same host: `by_device`, the lines
/// of the listing by the fixture's device, and `complete`, the lines of
/// the complete listing ahead of the local-table entry of the device's
/// address. The tool's JSON stays as the case scripted it.
fn print(kernel: &FakeKernel, by_device: &str, complete: &str) {
    let mut outputs = kernel.outputs.borrow_mut();
    outputs.insert(PRINTED_BY.to_owned(), Some(by_device.to_owned()));
    outputs.insert(PRINTED.to_owned(), Some(format!("{complete}{ENS6_LOCAL}")));
}

/// The routes a capture of the fixture's device records.
fn captured(fixture: &Fixture, kernel: &FakeKernel) -> Result<Vec<String>, EniError> {
    (fixture.host.net_state(kernel, "ens6")).map(|state| state.routes)
}

fn refused(detail: &'static str) -> Result<Vec<String>, EniError> {
    Err(EniError::Unverifiable(detail))
}

fn recorded(routes: &[&str]) -> Result<Vec<String>, EniError> {
    Ok(routes.iter().map(|route| (*route).to_owned()).collect())
}

/// A program's annotation behind an encapsulation is one string of the
/// encapsulation's object, whatever words it spells, and takes no member
/// of its route: the capture tells a route with a program by that member,
/// in the route's own encapsulation and in a next hop's, and refuses it
/// with `routes` on whatever device it stands, as the base refused every
/// route whose printed line held a program. A release reads the printed
/// listing, in which no word behind a program's name can be told from
/// the route's own, so a host that holds such a route binds no ENI. The
/// rows: another device's route whose annotation spells the fixture's
/// device, a table and a metric; one whose annotation spells the
/// device's whole prefix route; the program on a route of the device; in
/// a next hop on the device; and in a next hop on another device. The
/// control is the same route of another device with an encapsulation
/// that names no program, which leaves the capture as it is without it
/// and the record with the device's one route. A capture that read the
/// annotation's words would take the first row's route for the device's
/// own under the metric 5.
#[test]
fn a_program_s_annotation_behind_an_encapsulation_is_one_member_and_refuses_on_any_device() {
    let encapsulated = |block: &str, dev: &str| {
        format!(
            r#"{{"type":"1","dst":"10.60.0.0/16","encap":{{"encap_type":{block}}},"gateway":"10.0.0.1","dev":"{dev}","table":"254","protocol":"3","scope":"0","flags":[]}}"#
        )
    };
    let program = |name: &str| format!(r#""bpf","in":"{name}","headroom":0"#);
    let hops = |first: &str| {
        format!(
            r#"{{"type":"1","dst":"10.61.0.0/16","table":"254","protocol":"3","scope":"0","flags":[],"nexthops":[{{"encap":{{"encap_type":"bpf","in":"audit dev ens6"}},"gateway":"10.0.1.1","dev":"{first}","weight":1,"flags":[]}},{{"gateway":"10.0.0.1","dev":"ens5","weight":1,"flags":[]}}]}}"#
        )
    };
    let spelled = "audit dev ens6 table 254 metric 5";
    let whole = "x 10.0.1.0/24 dev ens6 proto kernel scope link src 10.0.1.5 metric 1003";
    let own = encapsulated(&program("audit"), "ens6");
    let rows = [
        (
            "an annotation that spells the device, a table and a metric",
            encapsulated(&program(spelled), "ens5"),
            None,
            format!("10.60.0.0/16  encap bpf in {spelled} headroom 0 via 10.0.0.1 dev ens5 \n"),
            refused("routes"),
        ),
        (
            "an annotation that spells the device's prefix route",
            encapsulated(&program(whole), "ens5"),
            None,
            format!("10.60.0.0/16  encap bpf in {whole} headroom 0 via 10.0.0.1 dev ens5 \n"),
            refused("routes"),
        ),
        (
            "the program on a route of the device",
            own.clone(),
            Some(by(&own)),
            String::new(),
            refused("routes"),
        ),
        (
            "the program in a next hop on the device",
            hops("ens6"),
            None,
            String::new(),
            refused("routes"),
        ),
        (
            "the program in a next hop on another device",
            hops("ens5"),
            None,
            String::new(),
            refused("routes"),
        ),
        (
            "the control: an encapsulation that names no program",
            encapsulated(r#""mpls","dst":"100""#, "ens5"),
            None,
            "10.60.0.0/16  encap mpls 100 via 10.0.0.1 dev ens5 \n".to_owned(),
            recorded(&[OWN]),
        ),
    ];
    for (name, route, own, printed, expected) in rows {
        let fixture = Fixture::new(512);
        let kernel = fake_routes4::kernel(&fixture.host);
        let by_device: Vec<String> = [by(OWN4), by(LOCAL4)].into_iter().chain(own).collect();
        let by_device: Vec<&str> = by_device.iter().map(String::as_str).collect();
        script(&kernel, &[OWN4, &route, LOCAL4], &by_device);
        print(&kernel, &format!("{OWN} \n"), &printed);
        assert_eq!(captured(&fixture, &kernel), expected, "{name}");
    }
}

/// A host that names a protocol `nexthop`, a scope `dev` and a table
/// `metric`, and whose devices are named `nexthop`, `metric` and `dev`,
/// prints those words where the printed reader takes attributes. Under
/// `-N` each is a number and a device's name is one string: the device's
/// route under the protocol the host names `nexthop` is recorded as
/// `proto 99`, its route at the scope the host names `dev` as `scope
/// 77`, the routes of the three devices are no route of the fixture's
/// device, and a route of another device in the table the host names
/// `metric`, at the destination of a recorded route, stands under no key
/// of the main table. No name of the host's files reaches the record.
#[test]
fn a_protocol_a_scope_a_table_and_a_device_named_by_the_tool_s_words_are_numbers_and_one_string() {
    let fixture = Fixture::new(512);
    let kernel = fake_routes4::kernel(&fixture.host);
    for (index, name) in [(2001, "nexthop"), (2002, "metric"), (2003, "dev")] {
        let link = Link::ether(index, name, "0a:00:00:00:20:01");
        (kernel.addressed.borrow_mut()).insert(name.to_owned(), link);
    }
    let protocol = r#"{"type":"1","dst":"10.9.0.0/16","gateway":"10.0.1.1","dev":"ens6","table":"254","protocol":"99","scope":"0","flags":[]}"#;
    let scope = r#"{"type":"1","dst":"10.8.0.0/16","dev":"ens6","table":"254","protocol":"3","scope":"77","flags":[]}"#;
    let others = [
        r#"{"type":"1","dst":"10.70.0.0/16","dev":"nexthop","table":"254","protocol":"3","scope":"253","flags":[]}"#,
        r#"{"type":"1","dst":"10.71.0.0/16","dev":"metric","table":"254","protocol":"3","scope":"253","metric":7,"flags":[]}"#,
        r#"{"type":"1","dst":"10.72.0.0/16","dev":"dev","table":"254","protocol":"3","scope":"253","flags":[]}"#,
        r#"{"type":"1","dst":"10.9.0.0/16","gateway":"10.0.0.1","dev":"ens5","table":"7","protocol":"3","scope":"0","flags":[]}"#,
    ];
    let complete: Vec<&str> = ([OWN4, protocol, scope].into_iter())
        .chain(others)
        .chain([LOCAL4])
        .collect();
    let by_device = [by(OWN4), by(protocol), by(scope), by(LOCAL4)];
    let by_device: Vec<&str> = by_device.iter().map(String::as_str).collect();
    script(&kernel, &complete, &by_device);
    print(
        &kernel,
        &format!("{OWN} \n10.9.0.0/16 via 10.0.1.1 proto nexthop \n10.8.0.0/16 scope dev \n"),
        "10.70.0.0/16 dev nexthop scope link \n10.71.0.0/16 dev metric scope link metric 7 \n\
         10.72.0.0/16 dev dev scope link \n10.9.0.0/16 via 10.0.0.1 dev ens5 table metric \n",
    );
    assert_eq!(
        captured(&fixture, &kernel),
        recorded(&[
            OWN,
            "10.9.0.0/16 via 10.0.1.1 proto 99",
            "10.8.0.0/16 scope 77"
        ])
    );
}

/// A host's names files can give a value the spelling of another's
/// number, and rename the values the tool holds names for: here table 7
/// is named `254`, protocol 99 is named `2`, scope 77 is named `253`,
/// and protocol 2, scope 253 and table 255 are renamed `core`, `wire`
/// and `near`. Its printed listing shows the device's own route under
/// protocol 99 and scope 77 as `proto 2 scope 253`, the words of a
/// kernel route at link scope, and a route of another device in table 7
/// as `table 254`, a route of the main table under the device's key.
/// Under `-N` the same routes are their numbers, and the capture records
/// what a host with no names file records: the prefix route under the
/// binder's own names of 2 and 253, and the other route as `proto 99
/// scope 77`. The second host prints the same routes with no names file.
#[test]
fn a_names_file_that_respells_and_renames_values_changes_no_word_of_the_record() {
    let own = r#"{"type":"1","dst":"10.9.0.0/16","dev":"ens6","table":"254","protocol":"99","scope":"77","flags":[]}"#;
    let other = r#"{"type":"1","dst":"10.9.0.0/16","gateway":"10.0.0.1","dev":"ens5","table":"7","protocol":"3","scope":"0","flags":[]}"#;
    let printed = [
        (
            "10.0.1.0/24 proto core scope wire src 10.0.1.5 metric 1003 \n\
             10.9.0.0/16 proto 2 scope 253 \n\
             local 10.0.1.5 table near proto core scope host src 10.0.1.5 \n",
            "10.9.0.0/16 via 10.0.0.1 dev ens5 table 254 \n",
        ),
        (
            "10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003 \n\
             10.9.0.0/16 proto 99 scope 77 \n\
             local 10.0.1.5 table local proto kernel scope host src 10.0.1.5 \n",
            "10.9.0.0/16 via 10.0.0.1 dev ens5 table 7 \n",
        ),
    ];
    let records = printed.map(|(by_device, complete)| {
        let fixture = Fixture::new(512);
        let kernel = fake_routes4::kernel(&fixture.host);
        let listed = [by(OWN4), by(own), by(LOCAL4)];
        let listed: Vec<&str> = listed.iter().map(String::as_str).collect();
        script(&kernel, &[OWN4, own, other, LOCAL4], &listed);
        print(&kernel, by_device, complete);
        captured(&fixture, &kernel)
    });
    let expected = recorded(&[OWN, "10.9.0.0/16 proto 99 scope 77"]);
    assert_eq!(records, [expected.clone(), expected]);
}

/// A type of service under a name of the host's file is the number the
/// tool prints for it under `-N`, `0x` and two hexadecimal digits, and
/// the record holds that form. A route of another device under the same
/// destination, type of service and metric stands under the recorded
/// route's key and refuses the capture, whatever name either listing
/// printed the type of service under, and a type of service in another
/// form than the tool's, as a tool without `-N` prints a name, refuses.
#[test]
fn a_type_of_service_is_its_number_in_the_record_and_in_the_key() {
    let serviced = |tos: &str| {
        format!(
            r#"{{"type":"1","dst":"10.9.0.0/16","tos":"{tos}","gateway":"10.0.1.1","dev":"ens6","table":"254","protocol":"3","scope":"0","flags":[]}}"#
        )
    };
    let other = r#"{"type":"1","dst":"10.9.0.0/16","tos":"0x10","gateway":"10.0.0.1","dev":"ens5","table":"254","protocol":"3","scope":"0","flags":[]}"#;
    let elsewhere = other.replace("0x10", "0x20");
    let rows = [
        (
            "0x10",
            None,
            recorded(&[OWN, "10.9.0.0/16 tos 0x10 via 10.0.1.1"]),
        ),
        (
            "0x10",
            Some(elsewhere.as_str()),
            recorded(&[OWN, "10.9.0.0/16 tos 0x10 via 10.0.1.1"]),
        ),
        ("0x10", Some(other), refused("routes")),
        ("lowdelay", None, refused("routes")),
        ("16", None, refused("routes")),
        ("0X10", None, refused("routes")),
    ];
    for (tos, beside, expected) in rows {
        let fixture = Fixture::new(512);
        let kernel = fake_routes4::kernel(&fixture.host);
        let own = serviced(tos);
        let complete: Vec<&str> = ([OWN4, own.as_str()].into_iter())
            .chain(beside)
            .chain([LOCAL4])
            .collect();
        let by_device = [by(OWN4), by(&own), by(LOCAL4)];
        let by_device: Vec<&str> = by_device.iter().map(String::as_str).collect();
        script(&kernel, &complete, &by_device);
        print(
            &kernel,
            &format!("{OWN} \n10.9.0.0/16 tos lowdelay via 10.0.1.1 \n"),
            "10.9.0.0/16 tos 0x10 via 10.0.0.1 dev ens5 \n",
        );
        assert_eq!(
            captured(&fixture, &kernel),
            expected,
            "{tos} beside {beside:?}"
        );
    }
}

/// The members `vrftable` and `endpoint` of an encapsulation stand in
/// the encapsulation's object: the table of a `seg6local` action and the
/// name of its program are no table and no word of the route. A route of
/// another device whose action names a table leaves the capture as it is
/// without it, in whatever table the action names, and the same route of
/// the device refuses. A route whose action names a program refuses on
/// either device, as every route with a program does, whatever the
/// program's name spells.
#[test]
fn the_members_vrftable_and_endpoint_of_an_encapsulation_are_none_of_the_route() {
    let action = |members: &str, dev: &str| {
        format!(
            r#"{{"type":"1","dst":"10.62.0.0/16","encap":{{"encap_type":"seg6local",{members}}},"dev":"{dev}","table":"254","protocol":"3","scope":"253","flags":[]}}"#
        )
    };
    let vrftable = r#""action":"End.DT4","vrftable":"255""#;
    let endpoint = r#""action":"End.BPF","endpoint":"x table 255 dev ens6 metric 1003""#;
    let rows = [
        (vrftable, "ens5", recorded(&[OWN])),
        (endpoint, "ens5", refused("routes")),
        (vrftable, "ens6", refused("routes")),
        (endpoint, "ens6", refused("routes")),
    ];
    for (members, dev, expected) in rows {
        let fixture = Fixture::new(512);
        let kernel = fake_routes4::kernel(&fixture.host);
        let route = action(members, dev);
        let own = (dev == "ens6").then(|| by(&route));
        let by_device: Vec<String> = [by(OWN4), by(LOCAL4)].into_iter().chain(own).collect();
        let by_device: Vec<&str> = by_device.iter().map(String::as_str).collect();
        script(&kernel, &[OWN4, &route, LOCAL4], &by_device);
        assert_eq!(captured(&fixture, &kernel), expected, "{members} on {dev}");
    }
}

/// A listing of one table prints no `table` member on any route: the
/// tool looks the word `all` up among the host's table names before it
/// reads it as every table. A route without the member refuses the
/// capture with `tables`, wherever it stands and whatever else it holds:
/// in a complete listing no route of which holds one, on one route of
/// another device among routes that hold theirs, and in the listing by
/// device beside a complete listing that holds each. A listing in which
/// every route holds the member and none stands outside the main table
/// is refused with `tables` as well, by the judgment the base made of
/// printed words: no route shows the listing to be of every table.
#[test]
fn a_route_that_lacks_its_table_member_refuses_the_capture_with_tables() {
    let tableless = |object: &str| {
        let (table, main) = (r#""table":"254","#, r#""table":"255","#);
        assert!(
            object.contains(table) || object.contains(main),
            "premise: {object}"
        );
        object.replacen(table, "", 1).replacen(main, "", 1)
    };
    let other = r#"{"type":"1","dst":"10.70.0.0/16","dev":"ens5","table":"254","protocol":"3","scope":"253","flags":[]}"#;
    let whole = vec![by(OWN4), by(LOCAL4)];
    let bare: Vec<String> = whole.iter().map(|object| tableless(object)).collect();
    let rows: [(&str, Vec<String>, Vec<String>, _); 5] = [
        (
            "the control",
            vec![OWN4.to_owned(), other.to_owned(), LOCAL4.to_owned()],
            whole.clone(),
            recorded(&[OWN]),
        ),
        (
            "no route of either listing holds its table",
            vec![tableless(OWN4), tableless(other), tableless(LOCAL4)],
            bare.clone(),
            refused("tables"),
        ),
        (
            "one route of another device lacks its table",
            vec![OWN4.to_owned(), tableless(other), LOCAL4.to_owned()],
            whole,
            refused("tables"),
        ),
        (
            "the listing by device lacks its tables",
            vec![OWN4.to_owned(), other.to_owned(), LOCAL4.to_owned()],
            bare,
            refused("tables"),
        ),
        (
            "each route holds its table and none stands outside main",
            vec![OWN4.to_owned(), other.to_owned()],
            vec![by(OWN4)],
            refused("tables"),
        ),
    ];
    for (name, complete, by_device, expected) in rows {
        let fixture = Fixture::new(512);
        let kernel = fake_routes4::kernel(&fixture.host);
        let complete: Vec<&str> = complete.iter().map(String::as_str).collect();
        let by_device: Vec<&str> = by_device.iter().map(String::as_str).collect();
        script(&kernel, &complete, &by_device);
        assert_eq!(captured(&fixture, &kernel), expected, "{name}");
    }
}

/// A route of the device with the metric `mtu 1400` and the metric 7, as
/// the complete listing holds it: the tool's JSON prints no member for a
/// metric's lock.
const METERED: &str = r#"{"type":"1","dst":"10.9.0.0/16","gateway":"10.0.1.1","dev":"ens6","table":"254","protocol":"3","scope":"0","metric":7,"flags":[],"metrics":[{"mtu":1400}]}"#;

/// The message of that route in the route dump with its `mtu` locked, as
/// the dump's reader hands it on: the bytes of `saved_tests::LOCKED`,
/// worked by hand from the kernel's layout, with the sequence number and
/// the port as zeros. The lock mask is the attribute `0800010004000000`,
/// the bit at the number 2 of `mtu`, and the device's index the last
/// attribute, `0800040006000000`.
const LOCKED: &str = "58000000180022000000000000000000\
                      02100000fe03000100000000\
                      08000f00fe000000080001000a0900000800060007000000\
                      1400080008000100040000000800020078050000\
                      080005000a0001010800040006000000";
/// The same message with no lock: its metrics hold the `mtu` alone.
const UNLOCKED: &str = "50000000180022000000000000000000\
                        02100000fe03000100000000\
                        08000f00fe000000080001000a0900000800060007000000\
                        0c0008000800020078050000\
                        080005000a0001010800040006000000";

/// The lock of a metric stands in the route's message of the route dump
/// and in no member of the tool's JSON, so one listing is two routes:
/// the capture asks for the dump where a route of the device holds
/// metrics, and records `mtu lock 1400` behind a message that locks the
/// metric and `mtu 1400` behind one that does not. The route has to meet
/// exactly one message, by type, destination, type of service, table,
/// metric and the device's index. The capture refuses with `routes`
/// where none meets it, as where the route changed between the listing
/// and the dump or the dump names another device, where two meet it,
/// where the mask locks a metric the route does not hold or the reader
/// knows no name for, and where a line is cut short; and with `ip`
/// where the dump's run fails. A capture that took the lock from the
/// JSON would record the first two rows alike, and one that took the
/// first message of the destination would record a lock of another
/// route.
#[test]
fn the_lock_of_a_metric_is_read_from_the_one_message_of_the_dump_that_names_the_route() {
    let locked = "10.9.0.0/16 via 10.0.1.1 metric 7 mtu lock 1400";
    let unlocked = "10.9.0.0/16 via 10.0.1.1 metric 7 mtu 1400";
    let changed = LOCKED.replace("0800060007000000", "0800060008000000");
    let elsewhere = LOCKED.replace("0800040006000000", "0800040005000000");
    let unheld = LOCKED.replace("0800010004000000", "0800010004040000");
    let unknown = LOCKED.replace("0800010004000000", "0800010004001000");
    let cut = &LOCKED[..LOCKED.len() - 8];
    let rows: [(&str, Option<String>, _); 10] = [
        (
            "a locked metric",
            Some(format!("{LOCKED}\n")),
            recorded(&[OWN, locked]),
        ),
        (
            "the metric with no lock",
            Some(format!("{UNLOCKED}\n")),
            recorded(&[OWN, unlocked]),
        ),
        ("a dump of no route", Some(String::new()), refused("routes")),
        (
            "the route under another metric",
            Some(format!("{changed}\n")),
            refused("routes"),
        ),
        (
            "the route on another device",
            Some(format!("{elsewhere}\n")),
            refused("routes"),
        ),
        (
            "two messages of the route",
            Some(format!("{LOCKED}\n{UNLOCKED}\n")),
            refused("routes"),
        ),
        (
            "a lock on a metric the route does not hold",
            Some(format!("{unheld}\n")),
            refused("routes"),
        ),
        (
            "a lock on a metric of no name",
            Some(format!("{unknown}\n")),
            refused("routes"),
        ),
        (
            "a message cut short",
            Some(format!("{cut}\n")),
            refused("routes"),
        ),
        ("a failed run of the dump", None, refused("ip")),
    ];
    for (name, dump, expected) in rows {
        let fixture = Fixture::new(512);
        let kernel = fake_routes4::kernel(&fixture.host);
        let by_device = [by(OWN4), by(METERED), by(LOCAL4)];
        let by_device: Vec<&str> = by_device.iter().map(String::as_str).collect();
        script(&kernel, &[OWN4, METERED, LOCAL4], &by_device);
        (kernel.outputs.borrow_mut()).insert(SAVED4.to_owned(), dump);
        assert_eq!(captured(&fixture, &kernel), expected, "{name}");
        let dumps = (kernel.runs.borrow().iter())
            .filter(|run| *run == SAVED4)
            .count();
        assert_eq!(dumps, 1, "{name}: the runs of the dump");
    }
    // A route of another device with metrics asks for no dump: its lock is no word of a record.
    let fixture = Fixture::new(512);
    let kernel = fake_routes4::kernel(&fixture.host);
    let other = METERED.replace(r#""dev":"ens6""#, r#""dev":"ens5""#);
    let other = other.replace("10.9.0.0/16", "10.70.0.0/16");
    let other = other.replace(r#""gateway":"10.0.1.1","#, r#""gateway":"10.0.0.1","#);
    let by_device = [by(OWN4), by(LOCAL4)];
    let by_device: Vec<&str> = by_device.iter().map(String::as_str).collect();
    script(&kernel, &[OWN4, &other, LOCAL4], &by_device);
    (kernel.outputs.borrow_mut()).insert(SAVED4.to_owned(), None);
    assert_eq!(captured(&fixture, &kernel), recorded(&[OWN]));
    assert!(!kernel.runs.borrow().iter().any(|run| run == SAVED4));
}

/// The message of the route of [`METERED`] whose metrics are `nest`, the
/// attributes inside the message's block of metrics as hexadecimal
/// digits: the message of [`UNLOCKED`] around another block. The two
/// lengths grow with the block: the message's, 72 bytes around it, and
/// the block's own four.
fn metered(nest: &str) -> String {
    let block = nest.len() / 2 + 4;
    format!(
        "{:02x}000000180022000000000000000000\
         02100000fe03000100000000\
         08000f00fe000000080001000a0900000800060007000000\
         {block:02x}000800{nest}\
         080005000a0001010800040006000000\n",
        68 + block
    )
}

/// The lock and the value of a metric come from two processes, the dump
/// and the listing, so the capture holds the listing's metrics against
/// the route's message: a lock is recorded only beside the value it
/// stood with. The attributes of each row's block are worked by hand: a
/// metric is eight bytes, its length, its number and its value (`mtu`
/// the number 2, `window` 3, the features 12), the lock mask stands
/// under the number 1, and a congestion control, the number 16, holds
/// its name with the byte that ends it.
///
/// The capture records the route where each member is the message's: a
/// number as the kernel holds it, 0 for a locked metric the message does
/// not hold, which is what the tool prints for it, the congestion
/// control's name, and the feature the listing names as the message's
/// whole number. It refuses with `routes` where the message holds
/// another value, another name or another feature beside the listed one,
/// where either holds a metric that the other lacks, and where a value
/// is no four bytes. A capture that took the lock alone from the message
/// would record, in the second row, a lock that stood with an `mtu` of
/// 1500 beside the `mtu` of 1400 that the listing read.
#[test]
fn a_metric_of_the_listing_is_held_against_the_route_s_message_of_the_dump() {
    const MTU: &str = "0800020078050000";
    let route = "10.9.0.0/16 via 10.0.1.1 metric 7 mtu";
    let listed = |metrics: &str| METERED.replace(r#"{"mtu":1400}"#, metrics);
    let rows: [(&str, String, String, _); 13] = [
        (
            "the control: one value in both",
            listed(r#"{"mtu":1400}"#),
            metered(MTU),
            recorded(&[OWN, &format!("{route} 1400")]),
        ),
        (
            "a locked value that the listing read otherwise",
            listed(r#"{"mtu":1400}"#),
            metered("080001000400000008000200dc050000"),
            refused("routes"),
        ),
        (
            "a value that the listing read otherwise",
            listed(r#"{"mtu":1400}"#),
            metered("08000200dc050000"),
            refused("routes"),
        ),
        (
            "a metric of the message that the listing lacks",
            listed(r#"{"mtu":1400}"#),
            metered(&format!("{MTU}0800030064000000")),
            refused("routes"),
        ),
        (
            "a metric of the listing that the message lacks",
            listed(r#"{"mtu":1400,"window":100}"#),
            metered(MTU),
            refused("routes"),
        ),
        (
            "a locked metric that the message does not hold",
            listed(r#"{"mtu":1400,"window":0}"#),
            metered(&format!("0800010008000000{MTU}")),
            recorded(&[OWN, &format!("{route} 1400 window lock 0")]),
        ),
        (
            "a metric of 0 that the message neither holds nor locks",
            listed(r#"{"mtu":1400,"window":0}"#),
            metered(MTU),
            refused("routes"),
        ),
        (
            "a value of two bytes",
            listed(r#"{"mtu":1400}"#),
            metered("0600020078050000"),
            refused("routes"),
        ),
        (
            "a congestion control under one name in both",
            listed(r#"{"mtu":1400,"congestion":"reno"}"#),
            metered(&format!("{MTU}0900100072656e6f00000000")),
            recorded(&[OWN, &format!("{route} 1400 congctl reno")]),
        ),
        (
            "a congestion control under another name",
            listed(r#"{"mtu":1400,"congestion":"reno"}"#),
            metered(&format!("{MTU}0a0010006375626963000000")),
            refused("routes"),
        ),
        (
            "the feature the listing names",
            listed(r#"{"mtu":1400,"ecn":null}"#),
            metered(&format!("{MTU}08000c0001000000")),
            recorded(&[OWN, &format!("{route} 1400 features ecn")]),
        ),
        (
            "a feature beside the one the listing names",
            listed(r#"{"mtu":1400,"ecn":null}"#),
            metered(&format!("{MTU}08000c0011000000")),
            refused("routes"),
        ),
        (
            "a feature that the listing lacks",
            listed(r#"{"mtu":1400}"#),
            metered(&format!("{MTU}08000c0001000000")),
            refused("routes"),
        ),
    ];
    for (name, listed, dump, expected) in rows {
        let fixture = Fixture::new(512);
        let kernel = fake_routes4::kernel(&fixture.host);
        let by_device = [by(OWN4), by(&listed), by(LOCAL4)];
        let by_device: Vec<&str> = by_device.iter().map(String::as_str).collect();
        script(&kernel, &[OWN4, &listed, LOCAL4], &by_device);
        (kernel.outputs.borrow_mut()).insert(SAVED4.to_owned(), Some(dump));
        assert_eq!(captured(&fixture, &kernel), expected, "{name}");
    }
}

/// A record holds a route as words that white space parts, and the typed
/// route is read from those words, so a member whose string holds white
/// space would stand there as several words. The tool prints an address
/// and a flag as one word each; a member that holds white space refuses
/// the capture with `routes`, on a route of the device and on another
/// device's. A capture that wrote the string as it stands would read the
/// second row's route of `ens5` as one under no metric: it stands under
/// the key of the device's own route, destination and metric, where a
/// route of another device refuses, and would pass as a route under
/// another key.
#[test]
fn a_member_whose_string_is_no_one_word_refuses_the_capture() {
    let flagged = OWN4.replace(r#""flags":[]"#, r#""flags":["onlink realm 5"]"#);
    assert_ne!(flagged, OWN4, "premise: the route holds its flags");
    let under = |gateway: &str, metric: &str| {
        format!(
            r#"{{"type":"1","dst":"10.0.1.0/24","gateway":"{gateway}","dev":"ens5","table":"254","protocol":"3","scope":"0"{metric},"flags":[]}}"#
        )
    };
    let (worded, keyed, apart) = (
        under("10.0.0.1 metric 1003", ""),
        under("10.0.0.1", r#","metric":1003"#),
        under("10.0.0.1", ""),
    );
    let rows: [(&str, Vec<&str>, Vec<String>, _); 4] = [
        (
            "a flag of the device's route with words behind it",
            vec![&flagged, LOCAL4],
            vec![by(&flagged), by(LOCAL4)],
            refused("routes"),
        ),
        (
            "a gateway of another device's route with words behind it",
            vec![OWN4, &worded, LOCAL4],
            vec![by(OWN4), by(LOCAL4)],
            refused("routes"),
        ),
        (
            "the control: that route under the key, in the tool's members",
            vec![OWN4, &keyed, LOCAL4],
            vec![by(OWN4), by(LOCAL4)],
            refused("routes"),
        ),
        (
            "the control: that route under another key",
            vec![OWN4, &apart, LOCAL4],
            vec![by(OWN4), by(LOCAL4)],
            recorded(&[OWN]),
        ),
    ];
    for (name, complete, by_device, expected) in rows {
        let fixture = Fixture::new(512);
        let kernel = fake_routes4::kernel(&fixture.host);
        let by_device: Vec<&str> = by_device.iter().map(String::as_str).collect();
        script(&kernel, &complete, &by_device);
        assert_eq!(captured(&fixture, &kernel), expected, "{name}");
    }
}

/// The listing by device is a check of the complete listing and never
/// the source of a route. The two have to hold the same routes of the
/// device: the capture refuses with `routes` a route that the listing by
/// device alone holds, which a capture of the complete listing alone
/// would leave out of the record, a route whose metrics differ between
/// the two, a route of the listing by device that names a device, and a
/// route of another table that the listing by device alone holds. An
/// entry the kernel derives from the device's address counts in neither:
/// the listing by device may lack it. A listing by device outside the
/// form refuses as the complete one does, and its failed run refuses
/// with `ip`.
#[test]
fn the_listing_by_device_checks_the_complete_listing_and_is_no_source_of_a_route() {
    let extra =
        r#"{"type":"1","dst":"10.8.0.0/16","table":"254","protocol":"3","scope":"253","flags":[]}"#;
    let policy = extra.replace(r#""table":"254""#, r#""table":"7""#);
    let named = by(OWN4).replacen(r#""table""#, r#""dev":"ens5","table""#, 1);
    let other_mtu = by(METERED).replace("1400", "1500");
    type Row<'a> = (
        &'a str,
        &'a [&'a str],
        Option<Vec<String>>,
        Result<Vec<String>, EniError>,
    );
    let rows: [Row<'_>; 8] = [
        (
            "the control",
            &[OWN4, LOCAL4],
            Some(vec![by(OWN4), by(LOCAL4)]),
            recorded(&[OWN]),
        ),
        (
            "no derived entry by device",
            &[OWN4, LOCAL4],
            Some(vec![by(OWN4)]),
            recorded(&[OWN]),
        ),
        (
            "a route by device alone",
            &[OWN4, LOCAL4],
            Some(vec![by(OWN4), extra.to_owned()]),
            refused("routes"),
        ),
        (
            "metrics that differ",
            &[OWN4, METERED, LOCAL4],
            Some(vec![by(OWN4), other_mtu]),
            refused("routes"),
        ),
        (
            "a device in the listing by device",
            &[OWN4, LOCAL4],
            Some(vec![named]),
            refused("routes"),
        ),
        (
            "a route of another table by device alone",
            &[OWN4, LOCAL4],
            Some(vec![by(OWN4), policy]),
            refused("routes"),
        ),
        (
            "an element that is no object",
            &[OWN4, LOCAL4],
            Some(vec![by(OWN4), "7".to_owned()]),
            refused("routes"),
        ),
        ("a failed run", &[OWN4, LOCAL4], None, refused("ip")),
    ];
    for (name, complete, by_device, expected) in rows {
        let fixture = Fixture::new(512);
        let kernel = fake_routes4::kernel(&fixture.host);
        let listed = by_device.clone().unwrap_or_default();
        let listed: Vec<&str> = listed.iter().map(String::as_str).collect();
        script(&kernel, complete, &listed);
        if by_device.is_none() {
            (kernel.outputs.borrow_mut()).insert(format!("{ROUTES4_BY}ens6"), None);
        }
        (kernel.outputs.borrow_mut()).insert(SAVED4.to_owned(), Some(format!("{UNLOCKED}\n")));
        assert_eq!(captured(&fixture, &kernel), expected, "{name}");
    }
}

/// A route's device is the link of its `dev` in the link array of the
/// program of the links and the IPv4 rules, another process than the
/// route listing's. Here the fixture's device and `ens5` swap their
/// names between the two: the link listing still holds `ens6` at the
/// index 6, and the route listings, taken behind the swap, print the
/// other device's route `10.77.0.0/16` under `ens6`, in the complete
/// listing and in the listing by `ens6`, and the local-table entries of
/// the device's address under `ens5`. Joined by name, the other device's
/// route is the device's in both listings. A rename moves the host's
/// count of uevents, and the capture returns no state under a count that
/// moved across its listings: it ends at `name`. The control is the same
/// listings under a still count, which a capture with no such count
/// takes: it records the other device's route.
#[test]
fn two_links_that_swap_their_names_between_the_link_listing_and_the_route_listing_end_at_name() {
    let other = r#"{"type":"1","dst":"10.77.0.0/16","dev":"ens6","table":"254","protocol":"3","scope":"253","flags":[]}"#;
    let own = [
        r#"{"type":"2","dst":"10.0.1.5","dev":"ens5","table":"255","protocol":"2","scope":"254","prefsrc":"10.0.1.5","flags":[]}"#,
        r#"{"type":"3","dst":"10.0.1.255","dev":"ens5","table":"255","protocol":"2","scope":"253","prefsrc":"10.0.1.5","flags":[]}"#,
    ];
    let swapped = |moved: bool| {
        let fixture = Fixture::new(512);
        let kernel = fake_routes4::kernel(&fixture.host);
        // The device's address makes no prefix route, so its own routes are the two entries
        // of the local table.
        let address = fake_links::ens6_address().flag("noprefixroute");
        fake_links::script_addresses(&kernel, &fake_links::ens6(), &[address]);
        script(&kernel, &[other, own[0], own[1]], &[&by(other)]);
        if moved {
            let counter = fixture.host.sys.join("kernel/uevent_seqnum");
            let renamed = Box::new(move || std::fs::write(&counter, "7066\n").unwrap());
            kernel
                .during_run
                .replace(Some((ROUTES4.to_owned(), renamed)));
        }
        captured(&fixture, &kernel)
    };
    assert_eq!(
        swapped(false),
        recorded(&["10.77.0.0/16 scope link"]),
        "the control: the same listings under a still count"
    );
    assert_eq!(swapped(true), refused("name"));
}

/// The tool prints an encapsulation as an object from 6.3.0 on. At
/// 6.2.0 the member `encap` is a string and the encapsulation's own
/// members stand beside the route's, where a member of the route's name
/// would be the encapsulation's: a route with a string `encap` refuses
/// the capture with `routes`, on whatever device it stands.
#[test]
fn a_string_encap_the_form_of_6_2_refuses_the_capture_on_whatever_device() {
    for dev in ["ens5", "ens6"] {
        let fixture = Fixture::new(512);
        let kernel = fake_routes4::kernel(&fixture.host);
        let route = format!(
            r#"{{"type":"1","dst":"10.60.0.0/16","encap":"bpf","in":"audit","headroom":0,"gateway":"10.0.0.1","dev":"{dev}","table":"254","protocol":"3","scope":"0","flags":[]}}"#
        );
        let by_device = [by(OWN4), by(LOCAL4)];
        let by_device: Vec<&str> = by_device.iter().map(String::as_str).collect();
        script(&kernel, &[OWN4, &route, LOCAL4], &by_device);
        assert_eq!(captured(&fixture, &kernel), refused("routes"), "{dev}");
    }
}

/// A member the capture decides from holds a number of its own width and
/// no other: a metric, the id of a nexthop object and the value of a
/// metric of the device's route each refuse the capture with `routes`
/// where the number holds a sign, a fraction or an exponent or passes 32
/// bits, on whatever device the route stands for the first two. So a
/// change of such a number between two runs of the listing is a change
/// of its digits, which the settled run compares. A member the capture
/// reads nothing of, as `expires` of another device's route, may hold a
/// signed number; on a route of the device it is a member outside those
/// a release replays, and refuses.
#[test]
fn a_number_the_capture_decides_from_is_read_by_its_digits_or_refuses() {
    let other = |members: &str| {
        format!(
            r#"{{"type":"1","dst":"10.70.0.0/16","dev":"ens5","table":"254","protocol":"3","scope":"253",{members}"flags":[]}}"#
        )
    };
    let own = |metrics: &str| METERED.replace(r#"{"mtu":1400}"#, metrics);
    let expiring = OWN4.replacen(r#""flags":[]"#, r#""flags":[],"expires":-5"#, 1);
    let rows: [(String, Option<String>, _); 11] = [
        (other(r#""metric":4294967295,"#), None, recorded(&[OWN])),
        (other(r#""metric":4294967296,"#), None, refused("routes")),
        (other(r#""metric":-1,"#), None, refused("routes")),
        (other(r#""metric":1.5,"#), None, refused("routes")),
        (other(r#""metric":1e3,"#), None, refused("routes")),
        (other(r#""nhid":-1,"#), None, refused("routes")),
        (other(r#""nhid":4294967296,"#), None, refused("routes")),
        (other(r#""expires":-5,"#), None, recorded(&[OWN])),
        (
            own(r#"{"mtu":-1}"#),
            Some(by(&own(r#"{"mtu":-1}"#))),
            refused("routes"),
        ),
        (
            own(r#"{"mtu":1.4e3}"#),
            Some(by(&own(r#"{"mtu":1.4e3}"#))),
            refused("routes"),
        ),
        (expiring.clone(), None, refused("routes")),
    ];
    for (route, by_own, expected) in rows {
        let fixture = Fixture::new(512);
        let kernel = fake_routes4::kernel(&fixture.host);
        // The last row's route stands in the device's prefix route's place.
        let prefix = if route == expiring {
            by(&expiring)
        } else {
            by(OWN4)
        };
        let complete: Vec<&str> = match route == expiring {
            true => vec![&route, LOCAL4],
            false => vec![OWN4, &route, LOCAL4],
        };
        let by_device: Vec<String> = [prefix, by(LOCAL4)].into_iter().chain(by_own).collect();
        let by_device: Vec<&str> = by_device.iter().map(String::as_str).collect();
        script(&kernel, &complete, &by_device);
        (kernel.outputs.borrow_mut()).insert(SAVED4.to_owned(), Some(format!("{UNLOCKED}\n")));
        assert_eq!(captured(&fixture, &kernel), expected, "{route}");
    }
}

/// The fixture prints a case's printed routes in the tool's other forms,
/// and the capture's words for a route are the words the tool prints for
/// it. For the host of `fake_routes4::PRINTED`, whose routes iproute2
/// 6.10.0 printed in each form, the fixture's rendering of the printed
/// lines is the JSON that build printed for the complete listing, byte
/// for byte, and its rendering of the listing by the device is what the
/// build printed for `dev ens6`, the device's objects in their order
/// without their `dev`. Over the build's JSON without the device's two
/// routes of the table 10000, which refuse a capture, the capture
/// records the device's four routes of the main table in the words of
/// the build's printed listing by device: the record of a host with no
/// names file is the record a capture of printed words wrote.
#[test]
fn the_capture_records_the_words_a_build_of_the_tool_printed_for_the_same_routes() {
    let (printed, listed) = (fake_routes4::PRINTED, fake_routes4::LISTED);
    assert_eq!(fake_routes4::listed(&[], printed), listed);
    // The lines of the device as the listing by device prints them: without ` dev ens6`.
    let own: Vec<String> = (printed.lines())
        .filter(|line| line.contains(" dev ens6 "))
        .map(|line| line.replacen(" dev ens6 ", " ", 1))
        .collect();
    let objects: Vec<String> = (listed
        .trim_end()
        .trim_start_matches('[')
        .trim_end_matches(']'))
    .split("},{")
    .map(|object| {
        let object = object.trim_start_matches('{').trim_end_matches('}');
        format!("{{{object}}}")
    })
    .collect();
    assert_eq!(objects.len(), 11, "premise: the build's eleven routes");
    let of_device = |object: &&String| object.contains(r#""dev":"ens6","#);
    let by_device: Vec<String> = (objects.iter().filter(of_device))
        .map(|object| by(object))
        .collect();
    assert_eq!(
        fake_routes4::listed_by("ens6", &(own.join("\n") + "\n")),
        format!("[{}]\n", by_device.join(","))
    );
    let main = |object: &&String| !object.contains(r#""table":"10000""#);
    let complete: Vec<&str> = (objects.iter().filter(main)).map(String::as_str).collect();
    let by_device: Vec<&str> = (by_device.iter().filter(main))
        .map(String::as_str)
        .collect();
    let fixture = Fixture::new(512);
    let kernel = fake_routes4::kernel(&fixture.host);
    script(&kernel, &complete, &by_device);
    let expected: Vec<String> = (own.iter())
        .filter(|line| !line.contains(" table "))
        .map(|line| line.trim_end().to_owned())
        .collect();
    assert_eq!(
        expected,
        [
            "default via 10.0.1.1 proto dhcp src 10.0.1.5 metric 512",
            "10.0.0.2 via 10.0.1.1 proto dhcp src 10.0.1.5 metric 512",
            "10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 512",
            "10.0.1.1 proto dhcp scope link src 10.0.1.5 metric 512",
        ],
        "premise: the main-table lines of the build's listing by device"
    );
    assert_eq!(captured(&fixture, &kernel), Ok(expected));
}

/// A route's device is the one link of the name in its `dev`, in the
/// link array of the program of the links and the IPv4 rules: a route
/// whose `dev` no link of that array carries, one whose next hop's `dev`
/// none carries, and a route whose `dev` two links carry each refuse the
/// capture with `routes`, since no index can be read off the name. A
/// capture that passed such a route over as another device's could
/// leave a route of the device out of the record.
#[test]
fn a_route_whose_device_no_link_or_two_links_carry_refuses_the_capture() {
    let named = |dev: &str| {
        format!(
            r#"{{"type":"1","dst":"10.70.0.0/16","dev":"{dev}","table":"254","protocol":"3","scope":"253","flags":[]}}"#
        )
    };
    let hop = r#"{"type":"1","dst":"10.71.0.0/16","table":"254","protocol":"3","scope":"0","flags":[],"nexthops":[{"gateway":"10.0.0.1","dev":"ghost","weight":1,"flags":[]}]}"#;
    let twice = [
        Link::ether(5, "ens5", "0a:00:00:00:00:01"),
        fake_links::ens6(),
        Link::ether(9, "ens5", "0a:00:00:00:00:09"),
    ];
    let rows = [
        ("the control", named("ens5"), None, recorded(&[OWN])),
        (
            "a name no link carries",
            named("ghost"),
            None,
            refused("routes"),
        ),
        (
            "a next hop's name no link carries",
            hop.to_owned(),
            None,
            refused("routes"),
        ),
        (
            "a name two links carry",
            named("ens5"),
            Some(&twice),
            refused("routes"),
        ),
    ];
    for (name, route, links, expected) in rows {
        let fixture = Fixture::new(512);
        let kernel = fake_routes4::kernel(&fixture.host);
        let by_device = [by(OWN4), by(LOCAL4)];
        let by_device: Vec<&str> = by_device.iter().map(String::as_str).collect();
        script(&kernel, &[OWN4, &route, LOCAL4], &by_device);
        if let Some(links) = links {
            let listed = Some(fake_links::json_numeric(links));
            (kernel.outputs.borrow_mut()).insert(READ4[0].to_owned(), listed);
        }
        assert_eq!(captured(&fixture, &kernel), expected, "{name}");
    }
}

/// The route program prints one array for each of its two commands and
/// nothing else. An output outside that form is read for nothing and
/// refuses the capture with `ip`: a line of words behind the complete
/// listing's array, as a printed listing holds the words behind a
/// newline of a name, which count as no route and as no witness of a
/// table; a listing by device that printed nothing; a third array; and
/// an array that is cut short.
#[test]
fn an_output_of_the_route_program_outside_its_form_refuses_the_capture_with_ip() {
    let whole = format!("[{OWN4},{LOCAL4}]\n");
    let own = format!("[{},{}]\n", by(OWN4), by(LOCAL4));
    let stray = "10.8.0.0/16 dev ens6 table 7 scope link\n";
    let rows = [
        ("the control", whole.clone(), own.clone(), recorded(&[OWN])),
        (
            "a line behind the array",
            format!("{whole}{stray}"),
            own.clone(),
            refused("ip"),
        ),
        (
            "a listing by device that printed nothing",
            whole.clone(),
            String::new(),
            refused("ip"),
        ),
        (
            "a third array",
            whole.clone(),
            format!("{own}[]\n"),
            refused("ip"),
        ),
        (
            "an array cut short",
            whole[..whole.len() - 3].to_owned(),
            own.clone(),
            refused("ip"),
        ),
    ];
    for (name, complete, by_device, expected) in rows {
        let fixture = Fixture::new(512);
        let kernel = fake_routes4::kernel(&fixture.host);
        let mut outputs = kernel.outputs.borrow_mut();
        outputs.insert(ROUTES4.to_owned(), Some(complete));
        outputs.insert(format!("{ROUTES4_BY}ens6"), Some(by_device));
        drop(outputs);
        assert_eq!(captured(&fixture, &kernel), expected, "{name}");
    }
}

/// The fixture's kernel as one that honors the standard-output bound a
/// capture asks for a settled listing run of its route program: each
/// command of such a run is a run of the fixture's kernel under that
/// bound, as each is a process of the system kernel's under it. The
/// fixture's kernel by itself holds every command of a settled run to
/// the megabyte of a tool's run, whatever bound the capture names.
struct Wide<'k>(&'k FakeKernel);

/// A settled listing run of [`Wide`] under its bound, from its start to
/// its finish.
struct WideRun<'k> {
    kernel: &'k FakeKernel,
    program: String,
    args: Vec<String>,
    stdout: usize,
    input: String,
}

impl Started for WideRun<'_> {
    fn feed<'s>(mut self: Box<Self>, input: &str) -> Box<dyn Fed + 's>
    where
        Self: 's,
    {
        input.clone_into(&mut self.input);
        self
    }
}

impl Fed for WideRun<'_> {
    fn finish(self: Box<Self>) -> io::Result<String> {
        let args: Vec<&str> = self.args.iter().map(String::as_str).collect();
        (self.input.lines())
            .map(|command| {
                let fed = format!("{command}\n");
                (self.kernel).run_within(&self.program, &args, &fed, self.stdout)
            })
            .collect()
    }
}

impl Kernel for Wide<'_> {
    fn write(&self, _: &Path, _: &str) -> io::Result<()> {
        unreachable!("a capture writes nothing")
    }

    fn start<'k>(&'k self, program: &str, args: &[&str]) -> io::Result<Box<dyn Started + 'k>> {
        self.0.start(program, args)
    }

    fn start_listing<'k>(
        &'k self,
        program: &str,
        args: &[&str],
        stdout: Option<usize>,
    ) -> io::Result<Box<dyn Started + 'k>> {
        self.0.start_listing(program, args, stdout)
    }

    fn start_settled_listing<'k>(
        &'k self,
        program: &str,
        args: &[&str],
        census: Option<Box<Census<'k>>>,
    ) -> io::Result<Box<dyn Started + 'k>> {
        self.0.start_settled_listing(program, args, census)
    }

    fn start_settled_listing_within<'k>(
        &'k self,
        program: &str,
        args: &[&str],
        stdout: usize,
    ) -> io::Result<Box<dyn Started + 'k>> {
        Ok(Box::new(WideRun {
            kernel: self.0,
            program: program.to_owned(),
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            stdout,
            input: String::new(),
        }))
    }

    fn solicit(&self, _: &str, _: Ipv4Addr) -> io::Result<()> {
        unreachable!("a capture solicits no neighbor")
    }

    fn settle(&self, _: Duration) {
        unreachable!("a capture waits on its tools alone")
    }

    fn now(&self) -> Instant {
        self.0.now()
    }

    fn open_group(&self, _: &Path) -> io::Result<File> {
        unreachable!("a capture opens no group")
    }

    fn group_status(&self, _: &File) -> io::Result<u32> {
        unreachable!("a capture queries no group")
    }

    fn open_device(&self, _: &Path, _: bool) -> io::Result<File> {
        unreachable!("a capture opens no block device")
    }

    fn device_geometry(&self, _: &File) -> io::Result<(u32, u64)> {
        unreachable!("a capture reads no block device")
    }

    fn block_size(&self, _: &File) -> io::Result<u32> {
        unreachable!("a capture reads no block device")
    }

    fn set_block_size(&self, _: &File, _: u32) -> io::Result<()> {
        unreachable!("a capture sets no block size")
    }

    fn sync_device(&self, _: &File) -> io::Result<()> {
        unreachable!("a capture syncs no block device")
    }
}

/// A host whose printed listing of every table fits the megabyte of a
/// tool's run still binds. Its routes are the ones whose objects are
/// longest against their printed lines: each goes through the resilient
/// nexthop group 2, whose one member is on the device `a`, so its line
/// is `<address> nhid 2 \`, a tab, `nexthop dev a weight 2 ` and a line
/// feed, and its object under `-json -details -N`, worked by hand from
/// `print_route` and from `__print_nexthop_entry` of iproute2 6.10.0,
/// holds the group in the member `nh_info` with the longest value of
/// each of its members. As many stand as fit the megabyte with the
/// device's own two lines, and their objects are over nine megabytes. A
/// capture that held each JSON listing to the megabyte of a tool's run,
/// or to nine, would refuse this host with `ip`, which a capture of
/// printed words bound.
#[test]
fn a_host_whose_printed_route_listing_fits_the_bound_of_a_tool_run_binds() {
    /// What the tool runner captures of a tool's standard output.
    const PRINTED_BOUND: usize = 1 << 20;
    /// The group of a route as the details print it.
    const GROUP: &str = concat!(
        r#""nh_info":{"id":2,"group":[{"id":1,"weight":2}],"type":"resilient","#,
        r#""resilient_args":{"buckets":65535,"idle_timer":4.29497e+07,"#,
        r#""unbalanced_timer":4.29497e+07,"unbalanced_time":4.29497e+07},"#,
        r#""scope":"0","protocol":"255","flags":[],"#,
        r#""hw_stats":{"enabled":false,"used":false}}"#,
    );
    let fixture = Fixture::new(512);
    let kernel = fake_routes4::kernel(&fixture.host);
    let link = Link::ether(2001, "a", "0a:00:00:00:20:01");
    (kernel.addressed.borrow_mut()).insert("a".to_owned(), link);
    // The device's own prefix route and its local-table entry, as the complete listing prints them.
    let own = format!(
        "10.0.1.0/24 dev ens6 proto kernel scope link src 10.0.1.5 metric 1003 \n{ENS6_LOCAL}"
    );
    let (mut printed, mut objects) = (own.len(), vec![OWN4.to_owned(), LOCAL4.to_owned()]);
    for at in 0.. {
        let octet = |place: u32| 1 + at / 25usize.pow(place) % 25;
        let dst = format!("{}.{}.{}.{}", octet(3), octet(2), octet(1), octet(0));
        let line = format!("{dst} nhid 2 \\\tnexthop dev a weight 2 \n");
        if printed + line.len() > PRINTED_BOUND {
            break;
        }
        printed += line.len();
        objects.push(format!(
            r#"{{"type":"1","dst":"{dst}","nhid":2,"table":"254","protocol":"3","scope":"0","flags":[],{GROUP},"nexthops":[{{"dev":"a","weight":2,"flags":[]}}]}}"#
        ));
    }
    assert_eq!(
        objects[2].len() + 1,
        408,
        "premise: the longest object of a line of 41 bytes, with its comma"
    );
    let complete: Vec<&str> = objects.iter().map(String::as_str).collect();
    let by_device = [by(OWN4), by(LOCAL4)];
    let by_device: Vec<&str> = by_device.iter().map(String::as_str).collect();
    script(&kernel, &complete, &by_device);
    let listed = kernel.outputs.borrow()[ROUTES4]
        .as_ref()
        .map_or(0, String::len);
    assert!(
        printed > PRINTED_BOUND - 64 && listed > 9 * PRINTED_BOUND,
        "premise: {printed} printed bytes stand just under the bound, and {listed} bytes of objects past nine times it"
    );
    let state = fixture.host.net_state(&Wide(&kernel), "ens6");
    assert_eq!(state.map(|state| state.routes), recorded(&[OWN]));
}

/// The bound of each JSON route listing is ten megabytes: a listing of
/// exactly that many bytes binds, and one byte more refuses with `ip`.
/// The routes are of another device in the table 7, with objects of two
/// lengths a byte apart, so a count of each gives a listing of any
/// length to the byte. A capture that named a wider bound, or none,
/// would bind the second listing.
#[test]
fn a_route_listing_one_byte_past_its_own_bound_refuses_the_capture_with_ip() {
    /// The bound a capture names for each listing of its route program.
    const BOUND: usize = 10 << 20;
    // A route of `ens5` in the table 7, whose object is a byte longer for a third octet of three
    // digits than for one of two: the first octet has two digits and the second three.
    let filler = |third: usize, at: usize| {
        format!(
            r#"{{"type":"1","dst":"{}.{}.{third}.0/24","dev":"ens5","table":"7","protocol":"3","scope":"253","flags":[]}}"#,
            10 + at / 13_500,
            100 + at / 90 % 150,
        )
    };
    let read = |length: usize| {
        let fixture = Fixture::new(512);
        let kernel = fake_routes4::kernel(&fixture.host);
        let fixed = format!("[{OWN4},{LOCAL4}]\n").len();
        let short = filler(10, 0).len() + 1;
        assert_eq!(
            filler(100, 0).len() + 1,
            short + 1,
            "premise: two lengths a byte apart"
        );
        let (whole, longer) = ((length - fixed) / short, (length - fixed) % short);
        let filled: Vec<String> = (0..whole - longer)
            .map(|at| filler(10 + at % 90, 13_500 + at))
            .chain((0..longer).map(|at| filler(100 + at, 0)))
            .collect();
        let complete: Vec<&str> = ([OWN4, LOCAL4].into_iter())
            .chain(filled.iter().map(String::as_str))
            .collect();
        let by_device = [by(OWN4), by(LOCAL4)];
        let by_device: Vec<&str> = by_device.iter().map(String::as_str).collect();
        script(&kernel, &complete, &by_device);
        let listed = kernel.outputs.borrow()[ROUTES4]
            .as_ref()
            .map_or(0, String::len);
        assert_eq!(listed, length, "premise: the listing's length");
        let state = fixture.host.net_state(&Wide(&kernel), "ens6");
        state.map(|state| state.routes)
    };
    assert_eq!(read(BOUND), recorded(&[OWN]), "the bound's own length");
    assert_eq!(read(BOUND + 1), refused("ip"), "one byte more");
}
