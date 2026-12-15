//! A release of the ENI while another device holds a route under the key
//! of one of the ENI's recorded routes: the destination, type of service
//! and metric of a main-table route.
//!
//! The kernel appends an address's prefix route behind a route of another
//! device under the same key, so a second interface in the ENI's subnet
//! whose address has the metric of the ENI's holds the first route of that
//! key once the ENI's address returns. An IPv4 `route replace` whose exact
//! match stands behind another route of its key answers `EEXIST`, and one
//! with no exact match writes over the first route of the key. A release
//! therefore reads the host's routes between its addresses and its routes:
//! a recorded route whose key a route that is not the ENI's holds gets no
//! command where the ENI's own listing holds it, and `route append` where
//! it does not.
//!
//! Each release case binds the fixture's ENI alone over the fake kernel and
//! then plants the host's routes as `ip` lists them at the release, since a
//! capture refuses a host route under the key of a route of the ENI. The
//! fake kernel refuses each command the case names, as the kernel refuses
//! it in that state, and takes every other command. The cases on the read
//! itself give [`HostRoutes`] the output of one route read.

use std::collections::HashMap;

use super::binder::{BindError, mappings_path};
use super::binder_tests::{bind_eni, new_binder, observed, with_secondary};
use super::eni::HostRoutes;
use super::fixture::{ENI_BDF, ROUTE_READ};
use super::replay_control::lists;
use super::tool::LIMITS;

/// The route the fixture's bind records first: the prefix route of the
/// ENI's one address, as `ip` lists it by device.
const PREFIX_ROUTE: &str = "10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003";
/// A route through the subnet's router, which a case's bind records behind
/// the prefix route.
const GATEWAY_ROUTE: &str = "10.9.0.0/16 via 10.0.1.1";
/// The ENI's routes at a capture, listed by its name.
const CAPTURED_ROUTES: &str = "ip -4 -o route show table all dev ens6";
/// The ENI's own routes at a release, listed by its interface index.
const OWN_ROUTES: &str = ROUTE_READ[0];
/// The host's links at a release.
const LINKS: &str = ROUTE_READ[1];
/// Every IPv4 route of the host, at a capture and at a release.
const HOST_ROUTES: &str = ROUTE_READ[2];
/// The local-table entries the kernel derives from the ENI's address, as
/// the listing by device prints them.
const OWN_LOCAL: &str = "local 10.0.1.5 table local proto kernel scope host src 10.0.1.5 \n\
                         broadcast 10.0.1.255 table local proto kernel scope link src 10.0.1.5 \n";
/// The prefix route of the second interface of the ENI's subnet, under the
/// key of the ENI's prefix route, as the complete listing prints it.
const OTHER_PREFIX: &str =
    "10.0.1.0/24 dev ens7 proto kernel scope link src 10.0.1.7 metric 1003 \n";
/// The ENI's prefix route as the complete listing prints it.
const OWN_PREFIX: &str = "10.0.1.0/24 dev ens6 proto kernel scope link src 10.0.1.5 metric 1003 \n";
/// The link lines of the fixture's three interfaces, as `ip -o link show`
/// prints them.
const LINK_LINES: &str = "5: ens5: <BROADCAST,MULTICAST,UP,LOWER_UP> mtu 9001 qdisc mq state UP mode DEFAULT group default qlen 1000\\    link/ether 0a:00:00:00:00:01 brd ff:ff:ff:ff:ff:ff\n\
                          6: ens6: <BROADCAST,MULTICAST,UP,LOWER_UP> mtu 9001 qdisc mq state UP mode DEFAULT group default qlen 1000\\    link/ether 0a:11:22:33:44:55 brd ff:ff:ff:ff:ff:ff\n\
                          7: ens7: <BROADCAST,MULTICAST,UP,LOWER_UP> mtu 9001 qdisc mq state UP mode DEFAULT group default qlen 1000\\    link/ether 0a:77:77:77:77:77 brd ff:ff:ff:ff:ff:ff\\    altname enp0s7\n";

/// What one release showed: its answer, whether the record stayed, whether
/// it then holds the bytes the bind wrote, the
/// ENI's driver behind it, every command line the fake kernel ran, the
/// count of `ip` processes that ran them, and for each run the release
/// asked for with a standard-output bound of its own, its command lines and
/// that bound.
struct Released {
    answer: Result<(), String>,
    kept: bool,
    intact: bool,
    driver: Option<String>,
    runs: Vec<String>,
    processes: usize,
    wide: Vec<(Vec<String>, usize)>,
}

impl Released {
    /// Whether the release ran the command line `command`.
    fn ran(&self, command: &str) -> bool {
        self.runs.iter().any(|run| run == command)
    }

    /// The `ip route` command lines the release ran that write a route.
    fn route_commands(&self) -> Vec<&str> {
        self.runs
            .iter()
            .map(String::as_str)
            .filter(|run| run.starts_with("ip route ") && !lists(run))
            .collect()
    }

    /// Whether the release ended at the `network` step with the record
    /// kept as the bind wrote it, behind its addresses and ahead of every
    /// route command.
    fn failed_ahead_of_the_routes(&self) -> bool {
        let network =
            (self.answer.as_ref()).is_err_and(|error| error.contains("step: \"network\""));
        network
            && self.kept
            && self.intact
            && self.ran("ip addr replace 10.0.1.5/24 brd 10.0.1.255 metric 1003 dev if6")
            && self.route_commands().is_empty()
    }
}

/// The command line of the `ip route` command of `verb` that names `route`
/// on the ENI's index.
fn route(verb: &str, route: &str) -> String {
    format!("ip route {verb} {route} dev if6")
}

/// Binds the fixture's ENI beside a second interface of its subnet, the ENI
/// holding `captured`, route lines as `ip` lists them by device, behind its
/// prefix route. `script` then changes what the fake kernel prints and
/// refuses, and the ENI is released.
fn released_after(
    captured: &str,
    script: impl FnOnce(&mut HashMap<String, Option<String>>),
) -> Released {
    let (fixture, metadata) = with_secondary();
    let binder = new_binder(&fixture);
    binder.kernel.outputs.borrow_mut().insert(
        CAPTURED_ROUTES.into(),
        Some(format!("{PREFIX_ROUTE} \n{captured}")),
    );
    bind_eni(&binder, None, &metadata).expect("premise: the bind succeeds");
    script(&mut binder.kernel.outputs.borrow_mut());
    binder.kernel.runs.borrow_mut().clear();
    binder.kernel.processes.borrow_mut().clear();
    binder.kernel.wide.borrow_mut().clear();
    let record = mappings_path(&fixture.state_dir());
    let written = std::fs::read(&record).expect("premise: the bind wrote its record");
    let answer = binder.release(&[]).map_err(|error| format!("{error:?}"));
    let runs = binder.kernel.runs.borrow().clone();
    let starts = binder.kernel.processes.borrow().clone();
    let wide = (binder.kernel.wide.borrow().iter())
        .map(|&(process, bound)| {
            let end = starts.get(process + 1).copied().unwrap_or(runs.len());
            (runs[starts[process]..end].to_vec(), bound)
        })
        .collect();
    Released {
        answer,
        kept: record.exists(),
        intact: std::fs::read(&record).is_ok_and(|kept| kept == written),
        driver: observed(&fixture, ENI_BDF).0,
        runs,
        processes: starts.len(),
        wide,
    }
}

/// [`released_after`] on a host whose listing by the ENI's index prints
/// `own` and whose complete listing prints `host`, with each command line
/// of `refused` failing as its run.
fn released_recording(captured: &str, own: &str, host: &str, refused: &[String]) -> Released {
    released_after(captured, |outputs| {
        outputs.insert(OWN_ROUTES.into(), Some(own.into()));
        outputs.insert(HOST_ROUTES.into(), Some(host.into()));
        for command in refused {
            outputs.insert(command.clone(), None);
        }
    })
}

/// Binds the fixture's ENI beside a second interface of its subnet, then
/// releases it on a host whose listing by the ENI's index prints `own` and
/// whose complete listing prints `host`, with each command line of
/// `refused` failing as its run.
fn released_beside(own: &str, host: &str, refused: &[String]) -> Released {
    released_recording("", own, host, refused)
}

/// The second interface holds its prefix route under the key of the ENI's
/// recorded prefix route, ahead of the ENI's identical route, which the
/// kernel appended with the ENI's address. The kernel refuses a replace of
/// the ENI's route there, so the release runs none for it, ends `Ok` and
/// removes the record.
#[test]
fn a_release_beside_another_device_s_route_restores_the_eni_and_removes_the_record() {
    let replace = route("replace", PREFIX_ROUTE);
    let seen = released_beside(
        &format!("{PREFIX_ROUTE} \n{OWN_LOCAL}"),
        "10.0.1.0/24 dev ens7 proto kernel scope link src 10.0.1.7 metric 1003 \n\
         10.0.1.0/24 dev ens6 proto kernel scope link src 10.0.1.5 metric 1003 \n",
        std::slice::from_ref(&replace),
    );
    assert_eq!(
        (
            seen.answer.clone(),
            seen.kept,
            seen.driver.as_deref(),
            seen.ran(&replace)
        ),
        (Ok(()), false, Some("ena"), false),
        "(the release's answer, the record kept, the ENI's driver, a replace of the route whose key the other \
         device holds) behind the commands {:?}",
        seen.runs
    );
}

/// The control for the case above: the same bind and release on a host
/// whose routes under the recorded key are the ENI's alone. The ENI's route
/// in the complete listing, named by the ENI's device, is no other device's
/// route, so the release replaces the recorded route as it does on a host
/// with no other route.
#[test]
fn a_release_with_no_other_route_under_a_recorded_key_replaces_the_route() {
    let seen = released_beside(
        &format!("{PREFIX_ROUTE} \n{OWN_LOCAL}"),
        &format!(
            "{OWN_PREFIX}10.0.2.0/24 dev ens7 proto kernel scope link src 10.0.2.7 metric 1003 \n"
        ),
        &[],
    );
    assert_eq!(
        (seen.answer.clone(), seen.kept, seen.route_commands()),
        (Ok(()), false, vec![route("replace", PREFIX_ROUTE).as_str()]),
        "{:?}",
        seen.runs
    );
}

/// A release writes over no route of another device. The second interface
/// holds a route under the key of the ENI's recorded gateway route, and the
/// ENI's own listing does not hold that route: a replace would write over
/// the other device's route, the first of the key. The release appends the
/// recorded route behind it and runs no replace for it. The recorded prefix
/// route, whose key no other device holds, is replaced, ahead of the
/// gateway route as the replay orders them.
#[test]
fn a_recorded_route_absent_under_another_device_s_key_is_appended_and_never_replaced() {
    let seen = released_recording(
        &format!("{GATEWAY_ROUTE} \n"),
        &format!("{PREFIX_ROUTE} \n{OWN_LOCAL}"),
        &format!("{OWN_PREFIX}{GATEWAY_ROUTE} dev ens7 \n"),
        &[],
    );
    assert_eq!(
        (
            seen.answer.clone(),
            seen.kept,
            seen.route_commands(),
            seen.ran(&route("replace", GATEWAY_ROUTE))
        ),
        (
            Ok(()),
            false,
            vec![
                route("replace", PREFIX_ROUTE).as_str(),
                route("append", GATEWAY_ROUTE).as_str()
            ],
            false
        ),
        "{:?}",
        seen.runs
    );
}

/// With another device's route under the key of each recorded route and
/// each recorded route on the ENI already, the release has no route to
/// write: it runs the link listing, the batch of the MTU, the link state
/// and the address, and the route read, and starts no `ip` process behind
/// the read. The kernel refuses a replace and an append of either route in
/// that state, since each stands behind another route of its key, and the
/// fake kernel refuses the four commands. The ENI's listing shows its
/// routes with the state flags a down link gives them, which a record
/// leaves out.
#[test]
fn a_release_whose_every_recorded_route_stands_starts_no_route_batch() {
    let refused: Vec<String> = [PREFIX_ROUTE, GATEWAY_ROUTE]
        .iter()
        .flat_map(|recorded| ["replace", "append"].map(|verb| route(verb, recorded)))
        .collect();
    let seen = released_recording(
        &format!("{GATEWAY_ROUTE} \n"),
        &format!("{PREFIX_ROUTE} linkdown \n{GATEWAY_ROUTE} dead linkdown \n{OWN_LOCAL}"),
        &format!(
            "{OTHER_PREFIX}{OWN_PREFIX}{GATEWAY_ROUTE} dev ens7 \n{GATEWAY_ROUTE} dev ens6 \n"
        ),
        &refused,
    );
    assert_eq!(
        (
            seen.answer.clone(),
            seen.kept,
            seen.route_commands(),
            seen.processes
        ),
        (Ok(()), false, vec![], 3),
        "{:?}",
        seen.runs
    );
    assert_eq!(seen.runs[seen.runs.len() - 3..], ROUTE_READ);
}

/// A recorded route that gets no command leaves the routes behind it their
/// commands. The second interface holds the key of the recorded prefix
/// route alone, the state of the reproduction case, and the record holds a
/// gateway route behind the prefix route: the release runs no command for
/// the prefix route, which stands on the ENI, and replaces the gateway
/// route, whose key no other route holds.
#[test]
fn a_route_that_stands_leaves_the_routes_behind_it_their_commands() {
    let seen = released_recording(
        &format!("{GATEWAY_ROUTE} \n"),
        &format!("{PREFIX_ROUTE} \n{OWN_LOCAL}"),
        &format!("{OTHER_PREFIX}{OWN_PREFIX}"),
        &[
            route("replace", PREFIX_ROUTE),
            route("append", PREFIX_ROUTE),
        ],
    );
    assert_eq!(
        (seen.answer.clone(), seen.kept, seen.route_commands()),
        (
            Ok(()),
            false,
            vec![route("replace", GATEWAY_ROUTE).as_str()]
        ),
        "{:?}",
        seen.runs
    );
}

/// A read that fails keeps the record and writes no route. Each listing of
/// the route read fails in turn, the other device's route standing under
/// the recorded key: the release ends at the `network` step with the record
/// kept, behind the address and ahead of every route command.
#[test]
fn a_failed_route_read_fails_the_network_step_with_the_record_kept_and_no_route_command() {
    for failing in ROUTE_READ {
        let seen = released_after("", |outputs| {
            outputs.insert(OWN_ROUTES.into(), Some(format!("{PREFIX_ROUTE} \n")));
            outputs.insert(HOST_ROUTES.into(), Some(OTHER_PREFIX.into()));
            outputs.insert(failing.into(), None);
        });
        assert!(
            seen.failed_ahead_of_the_routes(),
            "{failing}: {:?} behind {:?}",
            seen.answer,
            seen.runs
        );
    }
}

/// A line of the complete listing the reader cannot read fails the
/// `network` step the same way, since the route it lists may stand under a
/// recorded key: an attribute cut off before its value, here the other
/// device's route without its metric's number.
#[test]
fn an_unreadable_line_of_the_complete_listing_fails_the_network_step_ahead_of_the_routes() {
    let seen = released_beside(
        &format!("{PREFIX_ROUTE} \n{OWN_LOCAL}"),
        &format!("{OWN_PREFIX}10.0.1.0/24 dev ens7 proto kernel scope link src 10.0.1.7 metric\n"),
        &[],
    );
    assert!(
        seen.failed_ahead_of_the_routes()
            && (seen.answer.as_ref()).is_err_and(|error| error.contains("InvalidData")),
        "{:?} behind {:?}",
        seen.answer,
        seen.runs
    );
}

/// A route read that lists no device at the ENI's interface index leaves
/// the ENI's routes in the complete listing untold from another device's,
/// and fails the `network` step as `NotFound` ahead of every route command.
#[test]
fn a_route_read_without_the_eni_s_link_line_fails_the_network_step_ahead_of_the_routes() {
    let seen = released_after("", |outputs| {
        let others: String = LINK_LINES
            .lines()
            .filter(|line| !line.starts_with("6:"))
            .fold(String::new(), |mut lines, line| {
                lines.push_str(line);
                lines.push('\n');
                lines
            });
        outputs.insert(LINKS.into(), Some(others));
    });
    assert!(
        seen.failed_ahead_of_the_routes()
            && (seen.answer.as_ref()).is_err_and(|error| error.contains("NotFound")),
        "{:?} behind {:?}",
        seen.answer,
        seen.runs
    );
}

/// A line of the ENI's own listing that the strict read refuses counts as
/// no identical route and fails no read. The listing holds a multipath
/// route, which `ip` 6.10 lists under each of its devices, and the recorded
/// prefix route under a flag no record holds. With the other device's route
/// under the recorded key, the release appends the recorded route, and the
/// kernel judges the append: a route that stands under such a flag is the
/// append's exact match, the kernel refuses it as it refuses the replace,
/// and the release ends at the `network` step with the record kept.
#[test]
fn a_line_of_the_eni_s_listing_the_strict_read_refuses_counts_as_no_identical_route() {
    let append = route("append", PREFIX_ROUTE);
    let seen = released_beside(
        &format!(
            "{PREFIX_ROUTE} rt_offload \n\
             10.60.0.0/16 \\\tnexthop via 10.0.1.1 dev ens6 weight 1 \\\tnexthop via 10.0.1.2 dev ens7 weight 1 \n\
             {OWN_LOCAL}"
        ),
        &format!("{OTHER_PREFIX}{OWN_PREFIX}"),
        &[route("replace", PREFIX_ROUTE), append.clone()],
    );
    assert_eq!(
        (
            (seen.answer.as_ref()).is_err_and(|error| error.contains("step: \"network\"")),
            seen.kept && seen.intact,
            seen.route_commands()
        ),
        (true, true, vec![append.as_str()]),
        "{:?} behind {:?}",
        seen.answer,
        seen.runs
    );
}

/// Recorded routes are written in the replay's order whatever verb each
/// gets: a link-scope route ahead of the route through its gateway. The
/// ENI records a link-scope route to `10.0.8.0/24` and, listed ahead of it,
/// a route through a gateway in that prefix. The other device holds the
/// key of the link-scope route and the ENI's listing holds no route of that
/// key, so the link-scope route is appended, ahead of the replace of the
/// gateway route that it reaches. The kernel refuses a route through a
/// gateway that no route of the device reaches yet.
#[test]
fn an_appended_route_keeps_its_place_ahead_of_a_replaced_route_through_its_gateway() {
    let (link, gateway) = ("10.0.8.0/24 scope link", "10.20.0.0/16 via 10.0.8.1");
    let seen = released_recording(
        &format!("{gateway} \n{link} \n"),
        &format!("{PREFIX_ROUTE} \n{OWN_LOCAL}"),
        &format!("{OWN_PREFIX}10.0.8.0/24 dev ens7 scope link \n"),
        &[],
    );
    assert_eq!(
        (seen.answer.clone(), seen.kept, seen.route_commands()),
        (
            Ok(()),
            false,
            vec![
                route("replace", PREFIX_ROUTE).as_str(),
                route("append", link).as_str(),
                route("replace", gateway).as_str()
            ]
        ),
        "{:?}",
        seen.runs
    );
}

/// A release that failed behind an append converges on its rerun. The
/// record holds the prefix route, a gateway route whose key another device
/// holds at the release, and a second gateway route. The first release
/// appends the first gateway route, and the kernel refuses its replace of
/// the second: it fails at `network` with the record kept. The ENI's own
/// listing shows the appended route from then on, so the second release
/// reads the routes again, runs no command for that route, replaces the
/// second gateway route and removes the record. A release that kept its
/// first read's verbs, or appended the route again, would be refused by the
/// kernel there.
#[test]
fn a_rerun_behind_a_committed_append_and_a_refused_route_reads_again_and_appends_nothing() {
    const LATER_ROUTE: &str = "10.8.0.0/16 via 10.0.1.1";
    let (fixture, metadata) = with_secondary();
    let binder = new_binder(&fixture);
    binder.kernel.outputs.borrow_mut().insert(
        CAPTURED_ROUTES.into(),
        Some(format!(
            "{PREFIX_ROUTE} \n{GATEWAY_ROUTE} \n{LATER_ROUTE} \n"
        )),
    );
    bind_eni(&binder, None, &metadata).expect("premise: the bind succeeds");
    let prefix = format!("{PREFIX_ROUTE} \n");
    let appended = format!("{prefix}{GATEWAY_ROUTE} \n");
    (binder.kernel.outputs.borrow_mut()).insert(
        HOST_ROUTES.into(),
        Some(format!("{OWN_PREFIX}10.9.0.0/16 via 10.0.2.1 dev ens7 \n")),
    );
    let mut queued = binder.kernel.queued.borrow_mut();
    queued.insert(OWN_ROUTES.into(), [Some(prefix), Some(appended)].into());
    queued.insert(route("replace", LATER_ROUTE), [None].into());
    drop(queued);
    let released = || {
        binder.kernel.runs.borrow_mut().clear();
        let answer = binder.release(&[]).map_err(|error| format!("{error:?}"));
        let routes: Vec<String> = (binder.kernel.runs.borrow().iter())
            .filter(|run| run.starts_with("ip route ") && !lists(run))
            .cloned()
            .collect();
        let network = (answer.as_ref()).is_err_and(|error| error.contains("step: \"network\""));
        (
            answer.is_ok(),
            network,
            mappings_path(&fixture.state_dir()).exists(),
            routes,
        )
    };
    assert_eq!(
        [released(), released()],
        [
            (
                false,
                true,
                true,
                vec![
                    route("replace", PREFIX_ROUTE),
                    route("append", GATEWAY_ROUTE),
                    route("replace", LATER_ROUTE),
                ]
            ),
            (
                true,
                false,
                false,
                vec![
                    route("replace", PREFIX_ROUTE),
                    route("replace", LATER_ROUTE)
                ]
            ),
        ],
        "(Ok, failed at network, the record kept, the route commands) of the two releases"
    );
}

/// The route read prints every link line of the host beside the two route
/// listings, so its run alone captures up to twice the bound of a tool run:
/// the link lines fit one bound in the restore's own link listing, and the
/// route listings fit one in a bind's capture. Every other run of the
/// release keeps the one bound.
#[test]
fn the_route_read_alone_runs_within_twice_the_bound_of_a_tool_run() {
    let seen = released_beside(
        &format!("{PREFIX_ROUTE} \n"),
        &format!("{OTHER_PREFIX}{OWN_PREFIX}"),
        &[],
    );
    assert_eq!(seen.answer, Ok(()), "{:?}", seen.runs);
    assert_eq!(
        seen.wide,
        [(ROUTE_READ.map(String::from).to_vec(), 2 * LIMITS.stdout)],
        "{:?}",
        seen.runs
    );
}

/// The verb [`HostRoutes`] gives each of `recorded` for a route read that
/// printed `own`, the fixture's link lines and `complete`.
fn verbs(own: &str, complete: &str, recorded: &[&str]) -> Vec<Option<&'static str>> {
    let output = format!("{own}{LINK_LINES}{complete}");
    let host = HostRoutes::read(&output, 6).expect("the route read reads");
    recorded.iter().map(|route| host.verb(route)).collect()
}

/// A recorded route stands on the ENI only in its recorded words, as a
/// strict read of the ENI's own listing keeps them: the state flags of a
/// down link apart. Beside the other device's route under the recorded key,
/// a route of the ENI under that key with another source, with a further
/// attribute or in another table, a line the strict read refuses and an
/// empty listing each leave the recorded route to be appended.
#[test]
fn a_recorded_route_stands_on_the_eni_only_in_its_recorded_words() {
    for (own, verb) in [
        (format!("{PREFIX_ROUTE} \n"), None),
        (format!("{PREFIX_ROUTE} dead linkdown \n"), None),
        (
            "10.0.1.0/24 proto kernel scope link src 10.0.1.6 metric 1003 \n".to_owned(),
            Some("append"),
        ),
        (format!("{PREFIX_ROUTE} mtu 1400 \n"), Some("append")),
        (format!("{PREFIX_ROUTE} table 7 \n"), Some("append")),
        (format!("{PREFIX_ROUTE} rt_offload \n"), Some("append")),
        (String::new(), Some("append")),
    ] {
        assert_eq!(
            verbs(&own, OTHER_PREFIX, &[PREFIX_ROUTE]),
            [verb],
            "{own:?}"
        );
    }
}

/// The key another route holds is the capture's: the destination, the type
/// of service and the metric of a main-table route. A route of another
/// device, or of a device-less type whatever device its line names, holds
/// the recorded route's key under the same three, and a route with a tunnel
/// encapsulation under the destination and the metric alone; the recorded
/// route, which the ENI's listing holds, then gets no command. A route that
/// differs in one of the three, or stands in another table, holds another
/// key, and the recorded route is replaced.
#[test]
fn another_route_holds_a_recorded_key_by_its_destination_type_of_service_and_metric() {
    let own = format!("{PREFIX_ROUTE} \n");
    for (other, verb) in [
        (OTHER_PREFIX, None),
        ("10.0.1.0/24 via 10.0.2.1 dev ens7 metric 1003 \n", None),
        ("blackhole 10.0.1.0/24 metric 1003 \n", None),
        ("unreachable 10.0.1.0/24 dev ens6 metric 1003 \n", None),
        (
            "10.0.1.0/24  encap ip id 5 src 0.0.0.0 dst 192.0.2.1 ttl 0 tos 16 via 10.0.2.1 dev ens7 table 7 metric 1003 \n",
            None,
        ),
        (
            "10.0.1.0/24 metric 1003 \\\tnexthop via 10.0.1.1 dev ens6 weight 1 \\\tnexthop via 10.0.2.1 dev ens7 weight 1 \n",
            None,
        ),
        ("10.0.1.0/24 nhid 7 via 10.0.2.1 metric 1003 \n", None),
        // `ip` ends a word at ASCII whitespace: the protocol's name here holds two no-break spaces.
        (
            "10.0.1.0/24 dev ens7 proto x\u{a0}table\u{a0}7 scope link metric 1003 \n",
            None,
        ),
        (OWN_PREFIX, Some("replace")),
        (
            "10.0.1.0/24 dev ens7 proto kernel scope link src 10.0.1.7 metric 1004 \n",
            Some("replace"),
        ),
        (
            "10.0.1.0/24 dev ens7 proto kernel scope link src 10.0.1.7 \n",
            Some("replace"),
        ),
        (
            "10.0.1.0/24 tos 0x10 dev ens7 scope link metric 1003 \n",
            Some("replace"),
        ),
        (
            "10.0.1.0/24 dev ens7 table 7 scope link metric 1003 \n",
            Some("replace"),
        ),
        (
            "10.0.1.0/25 dev ens7 scope link metric 1003 \n",
            Some("replace"),
        ),
        (
            "broadcast 10.0.1.255 dev ens7 table local proto kernel scope link src 10.0.1.7 \n",
            Some("replace"),
        ),
    ] {
        assert_eq!(verbs(&own, other, &[PREFIX_ROUTE]), [verb], "{other}");
    }
}

/// The ENI's routes in the complete listing are told by the name the link
/// line at its interface index gives, in the same route read, whatever name
/// the ENI had at its bind. Renamed `eth0`, its route under that name is
/// its own and the recorded route is replaced; a route under the name the
/// ENI had before, which another device has taken, is that device's, and
/// the recorded route is appended behind it. A link line that names a lower
/// device behind `@`, as a VLAN's does, gives no name that is the ENI's
/// alone, and every route reads as another device's.
#[test]
fn the_eni_s_routes_in_the_complete_listing_are_told_by_its_link_line_s_name() {
    let read = |links: &str, complete: &str| {
        let output = format!("{links}{complete}");
        let host = HostRoutes::read(&output, 6).expect("the route read reads");
        host.verb(PREFIX_ROUTE)
    };
    let renamed = LINK_LINES
        .replace("6: ens6:", "6: eth0:")
        .replace("7: ens7:", "7: ens6:");
    let under_eth0 = OWN_PREFIX.replace("dev ens6", "dev eth0");
    let vlan = LINK_LINES.replace("6: ens6:", "6: ens6.5@ens5:");
    let under_vlan = OWN_PREFIX.replace("dev ens6", "dev ens6.5");
    assert_eq!(
        [
            read(&renamed, &under_eth0),
            read(&renamed, OWN_PREFIX),
            read(&vlan, &under_vlan),
            read(&vlan, OWN_PREFIX),
        ],
        [
            Some("replace"),
            Some("append"),
            Some("append"),
            Some("append")
        ]
    );
}

/// A recorded route the reader cannot read has no key, and is replaced as
/// on a host with no other route; the kernel judges its words.
#[test]
fn a_recorded_route_without_a_key_is_replaced() {
    assert_eq!(
        verbs("", OTHER_PREFIX, &["10.0.1.0/24 metric", ""]),
        [Some("replace"), Some("replace")]
    );
}

/// A recorded route keeps its key under a word a strict read refuses, as a
/// record of an earlier admission rule may hold one, and under a type of
/// service: beside another device's route of that key it is appended, and a
/// route to the same destination with no type of service is replaced.
#[test]
fn a_recorded_route_holds_its_key_under_any_word_and_under_a_type_of_service() {
    assert_eq!(
        verbs(
            "",
            OTHER_PREFIX,
            &["10.0.1.0/24 scope link metric 1003 rt_offload"]
        ),
        [Some("append")]
    );
    assert_eq!(
        verbs(
            "",
            "10.0.7.0/24 tos 0x10 dev ens7 scope link \n",
            &["10.0.7.0/24 tos 0x10 scope link", "10.0.7.0/24 scope link"]
        ),
        [Some("append"), Some("replace")]
    );
}

/// A type of service holds a key by its value. `ip` prints one by the name
/// the host's table gives it, or as `0x` and its hexadecimal digits, and a
/// record keeps the word a capture listed, so a value that gained or lost
/// its name behind the bind lists in another word than the record's. A
/// word that is no such number holds the key of every type of service, and
/// the recorded route is appended; two numbers of other values, and a route
/// with no type of service, hold other keys.
#[test]
fn a_type_of_service_holds_a_recorded_key_by_its_value_and_under_a_name_by_any_value() {
    let recorded = ["10.0.7.0/24 tos 0x10 scope link"];
    for (other, verb) in [
        ("10.0.7.0/24 tos 0x10 dev ens7 scope link \n", "append"),
        ("10.0.7.0/24 tos 0X010 dev ens7 scope link \n", "append"),
        ("10.0.7.0/24 tos bulk dev ens7 scope link \n", "append"),
        ("10.0.7.0/24 tos 16 dev ens7 scope link \n", "append"),
        ("10.0.7.0/24 tos 0x08 dev ens7 scope link \n", "replace"),
        ("10.0.7.0/24 dev ens7 scope link \n", "replace"),
    ] {
        assert_eq!(verbs("", other, &recorded), [Some(verb)], "{other}");
    }
    assert_eq!(
        verbs(
            "",
            "10.0.7.0/24 tos 0x10 dev ens7 scope link \n",
            &["10.0.7.0/24 tos bulk scope link", "10.0.7.0/24 scope link"]
        ),
        [Some("append"), Some("replace")],
        "a record that holds the name"
    );
}

/// A route with a tunnel encapsulation holds every key of its destination
/// and is no route of the ENI, whatever the words behind its `encap` word
/// read as: the block prints ahead of the route's own attributes, and one
/// of its words can be a device's name. Here the tunnel's lower device is
/// named `metric`, so the block's last word and the route's own `dev` word
/// read as a metric, and the route, which has none, would hold no recorded
/// key by its metric. The recorded routes are appended behind it.
#[test]
fn a_route_with_an_encapsulation_holds_every_key_of_its_destination_and_is_not_the_eni_s() {
    for (other, recorded) in [
        (
            "10.9.0.0/16  encap xfrm if_id 0x5 link_dev metric dev ens7 scope link \n",
            GATEWAY_ROUTE,
        ),
        (
            "10.0.1.0/24  encap ip id 5 src 0.0.0.0 dst 192.0.2.1 ttl 0 tos 16 via 10.0.2.1 dev ens7 metric 7 \n",
            PREFIX_ROUTE,
        ),
        (
            "10.0.1.0/24  encap ip id 5 src 0.0.0.0 dst 192.0.2.1 ttl 0 tos 16 dev ens6 metric 1003 \n",
            PREFIX_ROUTE,
        ),
    ] {
        assert_eq!(verbs("", other, &[recorded]), [Some("append")], "{other}");
    }
}

/// A multipath route whose every next hop is on the ENI is the ENI's, and a
/// recorded route under its key is replaced, as on a host with no other
/// route. One with a next hop on another device, and one whose next hops
/// name no device, are not the ENI's, and the recorded route is appended.
#[test]
fn a_multipath_route_is_the_eni_s_only_with_every_next_hop_on_the_eni() {
    let recorded = ["10.9.0.0/16 via 10.0.1.1 metric 5"];
    for (hops, verb) in [
        (
            "nexthop via 10.0.1.1 dev ens6 weight 1 \\\tnexthop via 10.0.1.2 dev ens6 weight 1",
            "replace",
        ),
        (
            "nexthop via 10.0.1.1 dev ens6 weight 1 \\\tnexthop via 10.0.2.1 dev ens7 weight 1",
            "append",
        ),
        (
            "nexthop via 10.0.1.1 weight 1 \\\tnexthop via 10.0.1.2 weight 1",
            "append",
        ),
    ] {
        let other = format!("10.9.0.0/16 metric 5 \\\t{hops} \n");
        assert_eq!(verbs("", &other, &recorded), [Some(verb)], "{other}");
    }
}

/// The ENI's name is its link line's second word, and `ip` prints a name
/// that holds `@` as it prints a name with its lower device behind it. A
/// link line of the ENI with an `@` therefore tells no route of the
/// complete listing as the ENI's: here the ENI is named `data@blue` beside
/// a device named `data`, whose route under the recorded key leaves the
/// recorded route to be appended, as the ENI's own route does.
#[test]
fn a_name_that_holds_an_at_sign_tells_no_route_of_the_complete_listing_as_the_eni_s() {
    let links = LINK_LINES
        .replace("6: ens6:", "6: data@blue:")
        .replace("7: ens7:", "7: data:");
    let read = |complete: &str| {
        let output = format!("{links}{complete}");
        let host = HostRoutes::read(&output, 6).expect("the route read reads");
        host.verb(PREFIX_ROUTE)
    };
    assert_eq!(
        [
            read(&OTHER_PREFIX.replace("dev ens7", "dev data")),
            read(&OWN_PREFIX.replace("dev ens6", "dev data@blue")),
            read(""),
        ],
        [Some("append"), Some("append"), Some("replace")]
    );
}

/// The read names the ENI by `if<index>`, a word `ip` reads as a device's
/// name or altname ahead of an index. A link line of another index that
/// shows the word, as a name or as an altname, fails the read as
/// `NotFound`: the listing by device was then that device's. The ENI's own
/// line may show it.
#[test]
fn a_route_read_whose_link_lines_show_another_device_under_the_eni_s_word_is_refused() {
    let read = |links: &str| {
        HostRoutes::read(&format!("{links}{OTHER_PREFIX}"), 6)
            .map(drop)
            .map_err(|error| error.kind())
    };
    let own = LINK_LINES.replace(
        "0a:11:22:33:44:55 brd ff:ff:ff:ff:ff:ff",
        "0a:11:22:33:44:55 brd ff:ff:ff:ff:ff:ff\\    altname if6",
    );
    assert_ne!(own, LINK_LINES, "premise: the altname stands on the ENI");
    assert_eq!(
        [
            read(&own),
            read(&LINK_LINES.replace("altname enp0s7", "altname if6")),
            read(&LINK_LINES.replace("7: ens7:", "7: if6:")),
            read(&LINK_LINES.replace("5: ens5:", "5: if6@ens7:")),
        ],
        [
            Ok(()),
            Err(std::io::ErrorKind::NotFound),
            Err(std::io::ErrorKind::NotFound),
            Err(std::io::ErrorKind::NotFound),
        ]
    );
}

/// A refusal of the read names the read, the ENI's interface index, what
/// it refused and the head of the refused line, 240 characters at most: a
/// multipath route's line can run to kilobytes.
#[test]
fn a_refusal_of_the_route_read_names_the_read_the_index_and_the_head_of_its_line() {
    let unreadable = format!("10.0.9.0/24 {}metric", "proto x ".repeat(100));
    let output = format!("{LINK_LINES}{unreadable}\n");
    let error = (HostRoutes::read(&output, 6).map(drop)).expect_err("a metric with no value");
    let text = error.to_string();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData, "{text}");
    for part in [
        "the route read of interface index 6",
        "a line of the complete listing",
        "10.0.9.0/24 proto x proto x",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
    assert!(
        unreadable.len() > 800 && text.len() < 400,
        "the refusal shows the head of a line of {} bytes in {} bytes: {text}",
        unreadable.len(),
        text.len()
    );
}

/// The read takes its output as the ENI's own routes, then the link lines,
/// then the complete listing, and the ENI's name from the one link line its
/// index leads. `ip` prints a link's alias as it stands, so a newline in
/// one starts a line of the alias's own words. A second line led by the
/// ENI's index, ahead of the ENI's own or behind it, and a line led by an
/// index behind a route of the complete listing each fail the read as
/// `InvalidData`, where the first would name another device as the ENI and
/// the second would pass for a link line.
#[test]
fn a_route_read_out_of_its_three_sections_or_with_two_link_lines_of_the_eni_is_refused() {
    let read = |output: &str| {
        HostRoutes::read(output, 6)
            .map(drop)
            .map_err(|error| error.kind())
    };
    let aliased = LINK_LINES.replace(
        "brd ff:ff:ff:ff:ff:ff\n6: ens6:",
        "brd ff:ff:ff:ff:ff:ff\\    alias x\n6: ens7: y\n6: ens6:",
    );
    assert_ne!(aliased, LINK_LINES, "premise: the alias stands on ens5");
    for (output, answer) in [
        (format!("{LINK_LINES}{OTHER_PREFIX}"), Ok(())),
        (
            format!("{LINK_LINES}6: ens7: y\n{OTHER_PREFIX}"),
            Err(std::io::ErrorKind::InvalidData),
        ),
        (
            format!("{aliased}{OTHER_PREFIX}"),
            Err(std::io::ErrorKind::InvalidData),
        ),
        (
            format!("{LINK_LINES}{OTHER_PREFIX}9: ens9: <BROADCAST> mtu 1500\n"),
            Err(std::io::ErrorKind::InvalidData),
        ),
        (
            format!("{LINK_LINES}{OTHER_PREFIX}9: 10.0.9.0/24 metric\n"),
            Err(std::io::ErrorKind::InvalidData),
        ),
    ] {
        assert_eq!(read(&output), answer, "{output}");
    }
}

/// A failed bind's rollback restores the ENI's network state through the
/// function a release restores it through. The bind's write of the ENI to
/// `vfio-pci` fails behind the ENI's unbind from `ena`, and the host's
/// complete listing shows the second interface's route under the recorded
/// key from then on, where the bind's own captures listed no route of
/// another device. The rollback returns the ENI to `ena`, runs no replace
/// of the recorded route, which the kernel would refuse, and removes the
/// record; the bind answers its failed driver step.
#[test]
fn a_failed_bind_s_rollback_restores_beside_another_device_s_route() {
    let replace = route("replace", PREFIX_ROUTE);
    let listings = |bound: &[String]| bound.iter().filter(|run| *run == HOST_ROUTES).count();
    let (fixture, metadata) = with_secondary();
    let binder = new_binder(&fixture);
    bind_eni(&binder, None, &metadata).expect("premise: the bind succeeds");
    let captures = listings(&binder.kernel.runs.borrow());
    drop(binder);
    drop(fixture);

    let (fixture, metadata) = with_secondary();
    let binder = new_binder(&fixture);
    // The bind's captures read the complete listing `captures` times, each with no route of another device.
    binder.kernel.queued.borrow_mut().insert(
        HOST_ROUTES.into(),
        std::iter::repeat_n(Some(String::new()), captures).collect(),
    );
    let mut outputs = binder.kernel.outputs.borrow_mut();
    outputs.insert(
        OWN_ROUTES.into(),
        Some(format!("{PREFIX_ROUTE} \n{OWN_LOCAL}")),
    );
    outputs.insert(
        HOST_ROUTES.into(),
        Some(format!("{OTHER_PREFIX}{OWN_PREFIX}")),
    );
    outputs.insert(replace.clone(), None);
    drop(outputs);
    binder.kernel.fail.replace(Some("vfio-pci/bind"));
    let answer = bind_eni(&binder, None, &metadata);
    let runs = binder.kernel.runs.borrow();
    assert!(
        captures > 0,
        "premise: a bind's captures read the complete listing"
    );
    assert_eq!(
        (
            matches!(&answer, Err(BindError::Step { step: "bind", .. })),
            mappings_path(&fixture.state_dir()).exists(),
            observed(&fixture, ENI_BDF).0.as_deref(),
            runs.contains(&replace),
            runs[runs.len() - 3..] == ROUTE_READ,
        ),
        (true, false, Some("ena"), false, true),
        "(the bind fails at its driver step, the record kept, the ENI's driver, a replace of the route whose key \
         the other device holds, the rollback ends at its route read): {answer:?} behind {runs:?}"
    );
}
