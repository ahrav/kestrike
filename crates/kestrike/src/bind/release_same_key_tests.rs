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
use super::binder_tests::{bind_eni, new_binder, observed, untouched, with_secondary};
use super::eni::HostRoutes;
use super::fake_links::{self, Link};
use super::fixture::{ENI_BDF, ENI_MAC, ENS6_LOCAL, ROUTE_READ};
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
const LINKS: &str = ROUTE_READ[2];
/// Every IPv4 route of the host, at a capture and at a release.
const HOST_ROUTES: &str = ROUTE_READ[1];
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

/// The fixture's three interfaces as a release's first listing shows
/// them: the devices of [`LINK_LINES`].
fn first_links() -> Vec<Link> {
    vec![
        Link::ether(5, "ens5", "0a:00:00:00:00:01"),
        Link::ether(6, "ens6", ENI_MAC),
        Link::ether(7, "ens7", "0a:77:77:77:77:77").altname("enp0s7"),
    ]
}

/// [`first_links`] with `own` in the place of the ENI.
fn first_with(own: Link) -> Vec<Link> {
    let mut links = first_links();
    links[1] = own;
    links
}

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
/// write: it runs the read of the tool's version, the link listing, the
/// batch of the MTU, the link state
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
        (Ok(()), false, vec![], 4),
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
/// kept, behind the address and ahead of every route command. The listings
/// hold a route that lists its table, so the judgment of the tables has
/// nothing to refuse: the failure the release answers is the failed run's
/// own error,
/// and with no listing failing the same release ends `Ok`.
#[test]
fn a_failed_route_read_fails_the_network_step_with_the_record_kept_and_no_route_command() {
    let released = |failing: Option<&str>| {
        released_after("", |outputs| {
            outputs.insert(
                OWN_ROUTES.into(),
                Some(format!("{PREFIX_ROUTE} \n{OWN_LOCAL}")),
            );
            outputs.insert(
                HOST_ROUTES.into(),
                Some(format!("{OTHER_PREFIX}{OTHER_LOCAL}")),
            );
            if let Some(failing) = failing {
                outputs.insert(failing.into(), None);
            }
        })
    };
    let control = released(None);
    assert_eq!(
        (control.answer.clone(), control.kept),
        (Ok(()), false),
        "premise: the release beside these listings succeeds: {:?}",
        control.runs
    );
    for failing in ROUTE_READ {
        let seen = released(Some(failing));
        let failed_run = (seen.answer.as_ref()).is_err_and(|error| error.contains("\"refused\""));
        assert!(
            seen.failed_ahead_of_the_routes() && failed_run,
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
            && (seen.answer.as_ref()).is_err_and(|error| error.contains("InvalidData")
                && error.contains("a line of the complete listing")),
        "{:?} behind {:?}",
        seen.answer,
        seen.runs
    );
}

/// A route read that lists no device at the ENI's interface index leaves
/// the ENI's routes in the complete listing untold from another device's,
/// and fails the `network` step as `NotFound` ahead of every route command:
/// a read whose link lines are the other devices' alone, and a read that
/// printed nothing, as a reply lost whole leaves it.
#[test]
fn a_route_read_without_the_eni_s_link_line_fails_the_network_step_ahead_of_the_routes() {
    let others: String = LINK_LINES
        .lines()
        .filter(|line| !line.starts_with("6:"))
        .fold(String::new(), |mut lines, line| {
            lines.push_str(line);
            lines.push('\n');
            lines
        });
    for links in [others, String::new()] {
        let seen = released_after("", |outputs| {
            outputs.insert(LINKS.into(), Some(links.clone()));
        });
        assert!(
            seen.failed_ahead_of_the_routes()
                && (seen.answer.as_ref()).is_err_and(|error| error.contains("NotFound")
                    && error.contains("no link line is led by the index")),
            "the link lines {links:?}: {:?} behind {:?}",
            seen.answer,
            seen.runs
        );
    }
}

/// A line of the ENI's own listing that the strict read refuses, and that
/// the loose read takes for a route with no program's annotation, counts as
/// no identical route and fails no read; a line the loose read cannot read
/// either refuses the read. The listing holds a multipath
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
    let prefix = format!("{PREFIX_ROUTE} \n{OWN_LOCAL}");
    let appended = format!("{prefix}{GATEWAY_ROUTE} \n");
    (binder.kernel.outputs.borrow_mut()).insert(
        HOST_ROUTES.into(),
        Some(format!("{OWN_PREFIX}10.9.0.0/16 via 10.0.2.1 dev ens7 \n")),
    );
    let mut queued = binder.kernel.queued.borrow_mut();
    queued.insert(OWN_ROUTES.into(), [Some(prefix), Some(appended)].into());
    queued.insert(route("replace", LATER_ROUTE), [None].into());
    drop(queued);
    let record = mappings_path(&fixture.state_dir());
    let written = std::fs::read(&record).expect("premise: the bind wrote its record");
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
            std::fs::read(&record).ok().map(|kept| kept == written),
            routes,
        )
    };
    assert_eq!(
        [released(), released()],
        [
            (
                false,
                true,
                Some(true),
                vec![
                    route("replace", PREFIX_ROUTE),
                    route("append", GATEWAY_ROUTE),
                    route("replace", LATER_ROUTE),
                ]
            ),
            (
                true,
                false,
                None,
                vec![
                    route("replace", PREFIX_ROUTE),
                    route("replace", LATER_ROUTE)
                ]
            ),
        ],
        "(Ok, failed at network, the record kept byte for byte or `None` once removed, the route \
         commands) of the two releases"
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
        &format!("{PREFIX_ROUTE} \n{OWN_LOCAL}"),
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

/// The verb the read `host` gives the recorded route `route`, behind the
/// judgment that its listings are of every table, which a case's listings
/// pass by the local-table entry of the second interface's address.
fn verb_of(host: &HostRoutes<'_>, route: &str) -> Option<&'static str> {
    (host.of_every_table())
        .expect("premise: a route of the listings lists its table")
        .verb(route)
}

/// A read hands out a recorded route's verb only behind the judgment that
/// its listings are of every table. Listings of the one table a host names
/// `all` may have left out the route a replace would write over, so the
/// read of such listings gives no verb at all: its judgment fails as
/// `InvalidData`, here with the ENI's own listing empty and with its
/// prefix route in it, beside the named table's route. Beside a route that
/// lists its table the judgment passes and gives the verbs: a replace of
/// the recorded route, and no command for it where the other device's
/// route holds its key and the ENI's own listing holds the route.
#[test]
fn a_route_read_gives_a_verb_only_behind_the_judgment_that_its_listings_are_of_every_table() {
    let judged = |own: &str, complete: &str| {
        let output = format!("{own}{complete}{LINK_LINES}");
        let host = HostRoutes::read(&output, 6).expect("the route read reads");
        (host.of_every_table())
            .map(|routes| routes.verb(PREFIX_ROUTE))
            .map_err(|error| error.kind())
    };
    let own = format!("{PREFIX_ROUTE} \n");
    let refused = Err(std::io::ErrorKind::InvalidData);
    assert_eq!(
        [
            judged("", NAMED_TABLE_ROUTE),
            judged(&own, NAMED_TABLE_ROUTE),
            judged(&own, OTHER_PREFIX),
            judged("", &format!("{NAMED_TABLE_ROUTE}{OTHER_LOCAL}")),
            judged(&own, &format!("{OTHER_PREFIX}{OTHER_LOCAL}")),
        ],
        [refused, refused, refused, Ok(Some("replace")), Ok(None)],
        "(the verb of the recorded prefix route, or the judgment's refusal) beside the named table's \
         route with the ENI's listing empty and with its prefix route in it, beside the other \
         device's route under the recorded key alone; beside the named table's route and a route \
         that lists its table, and beside the other device's route and that route"
    );
}

/// The verb [`HostRoutes`] gives each of `recorded` for a route read that
/// printed `own`, the fixture's link lines and `complete`.
fn verbs(own: &str, complete: &str, recorded: &[&str]) -> Vec<Option<&'static str>> {
    let output = format!("{own}{complete}{OTHER_LOCAL}{LINK_LINES}");
    let host = HostRoutes::read(&output, 6).expect("the route read reads");
    recorded.iter().map(|route| verb_of(&host, route)).collect()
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
/// encapsulation under the destination alone, in any table; the recorded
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
/// the recorded route is appended behind it. The name is the link line's
/// whole word. An ENI has no lower device, and where its line prints one
/// behind `@`, as a VLAN's does, nothing in the read tells the part ahead
/// of the `@`, or the whole word, from the name of a device the link lines
/// do not show: the read refuses, whatever route the complete listing
/// holds.
#[test]
fn the_eni_s_routes_in_the_complete_listing_are_told_by_its_link_line_s_name() {
    let read = |links: &str, complete: &str| {
        let output = format!("{complete}{OTHER_LOCAL}{links}");
        HostRoutes::read(&output, 6)
            .map(|host| verb_of(&host, PREFIX_ROUTE))
            .map_err(|error| error.kind())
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
            Ok(Some("replace")),
            Ok(Some("append")),
            Err(std::io::ErrorKind::InvalidData),
            Err(std::io::ErrorKind::InvalidData),
        ]
    );
}

/// An ENI has no lower device, so `ip` prints its link word as its name
/// alone. A word with `@` is a name that holds one or a name with a lower
/// device behind it, and a word with the replacement character stands for
/// each name that differs from it in bytes that are no UTF-8, where a
/// decode put that character in their place; the tool's runner fails a
/// listing run with such bytes, and the read judges the character in
/// whatever output it is given. A device the link lines do not
/// show, as a listing that was cut and carries no flag leaves one out, may
/// hold the name such a word reads as, and its route under a recorded key
/// would read as the ENI's and be written over by a replace. The read
/// takes no name out of such a word and refuses: here the ENI's line reads
/// `data@blue` beside a route under `data@blue` and beside one under
/// `data`, and `ens` with the replacement character beside a route under
/// that word. The control, the plain word `ens6` beside a route under it,
/// reads, and the recorded route is replaced. A release beside the first
/// listing fails at its `network` step with the record kept.
#[test]
fn a_route_read_whose_link_line_of_the_eni_holds_an_at_sign_or_an_undecoded_byte_is_refused() {
    let shown: String = (LINK_LINES.lines().take(2))
        .map(|line| format!("{line}\n"))
        .collect();
    let read = |word: &str, route: &str| {
        let links = shown.replace("6: ens6:", &format!("6: {word}:"));
        HostRoutes::read(&format!("{route}{OTHER_LOCAL}{links}"), 6)
            .map(|host| verb_of(&host, GATEWAY_ROUTE))
            .map_err(|error| error.kind())
    };
    let refused = Err(std::io::ErrorKind::InvalidData);
    assert_eq!(
        [
            read("data@blue", "10.9.0.0/16 via 10.0.1.1 dev data@blue \n"),
            read("data@blue", "10.9.0.0/16 via 10.0.1.1 dev data \n"),
            read("ens\u{fffd}", "10.9.0.0/16 via 10.0.1.1 dev ens\u{fffd} \n"),
            read("ens6", "10.9.0.0/16 via 10.0.1.1 dev ens6 \n"),
        ],
        [refused, refused, refused, Ok(Some("replace"))],
        "(the at sign beside a route under the whole word, beside one under the part ahead of it, the \
         replacement character beside a route under its word, the plain word)"
    );
    let seen = released_after("", |outputs| {
        let links = LINK_LINES.replace("6: ens6:", "6: data@blue:");
        outputs.insert(LINKS.into(), Some(links));
        outputs.insert(
            HOST_ROUTES.into(),
            Some(OWN_PREFIX.replace("dev ens6", "dev data@blue")),
        );
    });
    assert!(
        seen.failed_ahead_of_the_routes()
            && (seen.answer.as_ref())
                .is_err_and(|error| error.contains("InvalidData")
                    && error.contains("names its device with")),
        "{:?} behind {:?}",
        seen.answer,
        seen.runs
    );
}

/// The one route of the table a host names `all`, as a listing narrowed to
/// that table prints it: no line of such a listing lists a `table`.
const NAMED_TABLE_ROUTE: &str = "10.200.0.0/16 via 10.0.2.1 dev ens7 \n";
/// A route of that table with an encapsulation block that lists a `table`
/// of its own.
const NAMED_TABLE_ENCAP: &str =
    "10.201.0.0/16  encap seg6local action End.T table 100 dev ens7 scope link \n";
/// The local-table entry of the second interface's address, as a listing
/// of every table prints it.
const OTHER_LOCAL: &str =
    "local 10.0.1.7 dev ens7 table local proto kernel scope host src 10.0.1.7 \n";

/// `ip` looks the word `all` of `table all` up among the host's table
/// names before it reads it as every table. On a host whose names file
/// gives a table that name, both route listings of a release's read hold
/// that one table and no line of them lists a `table`: the second
/// interface's main-table route under the recorded key is left out, and
/// the replace of the recorded route would write over it. A listing of
/// every table prints the `table` word on each route outside the main
/// table, so the read takes its listings as of every table only where one
/// route of either, with no encapsulation block, lists a `table`. Here the
/// ENI's own listing is empty and the complete listing holds the named
/// table's route, alone and beside a route whose encapsulation block
/// lists a `table`: the release fails at its `network` step behind the
/// addresses and ahead of every route command, with the record kept, and
/// its error names the two listings. A main-table route of the ENI in its
/// own listing lists no table and changes nothing. The controls hold one route that
/// lists its table, in the complete listing and in the ENI's own: the
/// release replaces the recorded route and removes the record.
#[test]
fn a_release_beside_route_listings_with_no_table_word_fails_ahead_of_every_route_command() {
    let released = |own: &str, host: &str| {
        let seen = released_recording("", own, host, &[]);
        let named = (seen.answer.as_ref()).is_err_and(|error| {
            error.contains("InvalidData")
                && error.contains("neither the device's own listing nor the complete listing")
        });
        (
            seen.failed_ahead_of_the_routes() && named,
            seen.answer.is_ok() && !seen.kept,
            seen.route_commands().len(),
        )
    };
    let both = format!("{NAMED_TABLE_ROUTE}{NAMED_TABLE_ENCAP}");
    let own_main = format!("{PREFIX_ROUTE} \n10.77.0.0/16 via 10.0.1.1 proto table \n");
    assert_eq!(
        [
            released("", NAMED_TABLE_ROUTE),
            released("", &both),
            released(&own_main, NAMED_TABLE_ROUTE),
            released(&own_main, &both),
            released("", &format!("{NAMED_TABLE_ROUTE}{OTHER_LOCAL}")),
            released(OWN_LOCAL, NAMED_TABLE_ROUTE),
            released(&format!("{own_main}{OWN_LOCAL}"), NAMED_TABLE_ROUTE),
        ],
        [
            (true, false, 0),
            (true, false, 0),
            (true, false, 0),
            (true, false, 0),
            (false, true, 1),
            (false, true, 1),
            (false, true, 1),
        ],
        "(failed at the network step ahead of the routes with the record kept and the listings named, \
         ended Ok with the record removed, the route commands) beside the named table's route, beside it \
         and a route whose encapsulation lists a table, each with the ENI's own listing empty and with \
         two main-table routes in it, one of a protocol named `table`; beside the named table's route \
         and a local-table entry of another device, beside it with the ENI's local-table entries in its \
         own listing, and with those behind the two main-table routes"
    );
}

/// `ip` prints a link's alias as it stands, so the words behind a newline
/// in one print on a line of their own. No route command printed such a
/// line. The route read asks for both route listings ahead of the link
/// lines, takes a line for a route only ahead of the first line an index
/// leads, and refuses a line behind that one that no index leads: it
/// reads no route and no witness of the tables out of it. Here the second
/// interface gains an alias behind the release's first listing, whose
/// second line reads as a local-table entry of the loopback device, and
/// the route listings hold the one route of the table a host names `all`,
/// with no word `table`: the release fails at its `network` step behind
/// the addresses and ahead of every route command, with the record kept,
/// and its error names the line. It fails the same way beside a route
/// that lists its table. The controls print no such alias: the listings
/// alone fail the release for their tables, and beside another device's
/// local-table entry the release replaces the recorded route.
///
/// A second line of the alias that is blank, or that an index leads, is a
/// line the link listing could print. The route read reads it
/// as nothing, or as a link line of that index, and the first listing
/// reads the alias as one string: it stops no release, and
/// no word of it is a route's. With such an alias in the first listing and
/// in the read's link lines the release ends as it does without it, for
/// its tables beside the named table's route alone and `Ok` beside a route
/// that lists its table.
#[test]
fn a_release_reads_no_route_and_no_table_witness_behind_an_alias_s_newline() {
    let aliased = |behind: &str| {
        let alias = format!("\\    alias x\n{behind}\\    altname enp0s7\n");
        let lines = LINK_LINES.replace("\\    altname enp0s7\n", &alias);
        assert_ne!(lines, LINK_LINES, "premise: the alias stands on ens7");
        lines
    };
    // The first interface has no altname, so its listing ends with its alias.
    let ending = |behind: &str| {
        let alias = format!("brd ff:ff:ff:ff:ff:ff\\    alias x\n{behind}\n6: ens6:");
        let lines = LINK_LINES.replace("brd ff:ff:ff:ff:ff:ff\n6: ens6:", &alias);
        assert_ne!(lines, LINK_LINES, "premise: the alias stands on ens5");
        lines
    };
    let entry = "local 10.9.9.9 dev lo table local proto kernel scope host src 10.9.9.9";
    let released = |links: Option<String>, first: Option<&str>, host: &str| {
        let seen = released_after("", |outputs| {
            outputs.insert(OWN_ROUTES.into(), Some(String::new()));
            outputs.insert(HOST_ROUTES.into(), Some(host.into()));
            if let Some(alias) = first {
                let mut listed = first_links();
                listed[0] = listed[0].clone().alias(alias);
                outputs.insert(fake_links::LINKS.into(), Some(fake_links::json(&listed)));
            }
            if let Some(links) = links {
                outputs.insert(LINKS.into(), Some(links));
            }
        });
        let named = |what: &str| {
            (seen.answer.as_ref())
                .is_err_and(|error| error.contains("InvalidData") && error.contains(what))
        };
        let ahead = seen.failed_ahead_of_the_routes();
        (
            ahead && named("a line behind the first link line that no index leads"),
            ahead && named("neither the device's own listing nor the complete listing"),
            seen.answer.is_ok() && !seen.kept,
            seen.route_commands().len(),
        )
    };
    let witnessed = format!("{NAMED_TABLE_ROUTE}{OTHER_LOCAL}");
    let line = (true, false, false, 0);
    let tables = (false, true, false, 0);
    let restored = (false, false, true, 1);
    assert_eq!(
        [
            released(Some(aliased(entry)), None, NAMED_TABLE_ROUTE),
            released(Some(aliased(entry)), None, &witnessed),
            released(None, None, NAMED_TABLE_ROUTE),
            released(None, None, &witnessed),
        ],
        [line, line, tables, restored],
        "(failed ahead of the routes for the line behind the alias's newline, failed ahead of the routes \
         for the tables, ended Ok with the record removed, the route commands) with the word `table` \
         behind the alias's newline beside the named table's route alone and beside a route that lists \
         its table; the controls, the same listings with no alias"
    );
    let blank = || Some(ending(""));
    let led = || Some(ending("8: y: table local"));
    assert_eq!(
        [
            released(blank(), Some("x\n"), NAMED_TABLE_ROUTE),
            released(led(), Some("x\n8: y: table local"), NAMED_TABLE_ROUTE),
            released(blank(), Some("x\n"), &witnessed),
            released(led(), Some("x\n8: y: table local"), &witnessed),
        ],
        [tables, tables, restored, restored],
        "(the same four) with an alias whose second line is blank and one whose second line an index \
         leads, in the first listing and in the read's link lines, beside the named table's route alone \
         and beside a route that lists its table"
    );
}

/// A record with no route gets no route command, so its release asks
/// nothing of the route listings: beside the listings of the case above,
/// in which no route lists a `table`, it reads the routes, runs no route
/// command, ends `Ok` and removes the record. The bind's capture lists the
/// local-table entries of the ENI's address and no main-table route.
#[test]
fn a_release_whose_record_holds_no_route_succeeds_beside_route_listings_with_no_table_word() {
    let (fixture, metadata) = with_secondary();
    let binder = new_binder(&fixture);
    (binder.kernel.outputs.borrow_mut()).insert(CAPTURED_ROUTES.into(), Some(OWN_LOCAL.into()));
    let bound = bind_eni(&binder, None, &metadata).expect("premise: the bind succeeds");
    let recorded = bound.eni.map(|eni| eni.net.routes);
    let mut outputs = binder.kernel.outputs.borrow_mut();
    outputs.insert(OWN_ROUTES.into(), Some(String::new()));
    outputs.insert(HOST_ROUTES.into(), Some(NAMED_TABLE_ROUTE.into()));
    drop(outputs);
    binder.kernel.runs.borrow_mut().clear();
    let answer = binder.release(&[]).map_err(|error| format!("{error:?}"));
    let runs = binder.kernel.runs.borrow();
    let routes = (runs.iter())
        .filter(|run| run.starts_with("ip route ") && !lists(run))
        .count();
    assert_eq!(
        (
            recorded,
            answer,
            mappings_path(&fixture.state_dir()).exists(),
            routes,
            runs.iter().any(|run| run == HOST_ROUTES),
        ),
        (Some(vec![]), Ok(()), false, 0, true),
        "(the recorded routes, the release's answer, the record kept, the route commands, the complete \
         listing read) behind {runs:?}"
    );
}

/// A capture admits a bind by what its route listings hold, and listings
/// of the one table a host names `all` hold neither the ENI's routes of
/// another table nor another device's route under a key of the ENI's. A
/// bind whose IPv4 listings no route shows to be of every table is
/// refused with `tables`, before any driver write and with no record:
/// here the ENI's own listing is empty, or holds the ENI's main-table
/// prefix route alone, and the complete listing holds the
/// named table's route. The control lists the same routes beside the
/// local-table entry of the second interface's address, and binds.
#[test]
fn a_bind_beside_route_listings_with_no_table_word_is_refused_before_any_driver_write() {
    let bound = |own: &str, host: &str| {
        let (fixture, metadata) = with_secondary();
        let binder = new_binder(&fixture);
        let mut outputs = binder.kernel.outputs.borrow_mut();
        outputs.insert(CAPTURED_ROUTES.into(), Some(own.to_owned()));
        outputs.insert(HOST_ROUTES.into(), Some(host.to_owned()));
        drop(outputs);
        let answer = bind_eni(&binder, None, &metadata)
            .map(|bound| bound.eni.map(|eni| eni.net.routes))
            .map_err(|error| format!("{error:?}"));
        (
            answer,
            untouched(&binder),
            mappings_path(&fixture.state_dir()).exists(),
        )
    };
    let own = format!("{PREFIX_ROUTE} \n");
    let refused = || (Err("Eni(Unverifiable(\"tables\"))".to_owned()), true, false);
    let witnessed = format!("{NAMED_TABLE_ROUTE}{OTHER_LOCAL}");
    assert_eq!(
        [
            bound("", NAMED_TABLE_ROUTE),
            bound(&own, NAMED_TABLE_ROUTE),
            bound("", &witnessed),
            bound(&own, &witnessed),
        ],
        [
            refused(),
            refused(),
            (Ok(Some(vec![])), false, true),
            (Ok(Some(vec![PREFIX_ROUTE.to_owned()])), false, true),
        ],
        "(the bind's answer with the routes it recorded, no driver write, a record) beside the named \
         table's route alone, with the ENI's own listing empty and with its prefix route in it, and \
         beside the named table's route with a local-table entry, the same two"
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

/// A recorded type of service holds its key beside every route of its
/// destination and metric. `ip` prints a value by the name the host's table
/// gives it, or as `0x` and its hexadecimal digits, reads a name ahead of a
/// number and prints no word for zero, so the table at the release decides
/// what the recorded word writes: a listed route under the same word, under
/// another number, under a name or with no type of service may hold the
/// key the replay writes, and the recorded route is appended. A recorded
/// route with no type of service writes zero, which a listed route with a
/// word never is, and is replaced.
#[test]
fn a_recorded_type_of_service_holds_its_key_beside_every_route_of_its_destination_and_metric() {
    let recorded = ["10.0.7.0/24 tos 0x10 scope link"];
    for other in [
        "10.0.7.0/24 tos 0x10 dev ens7 scope link \n",
        "10.0.7.0/24 tos 0X010 dev ens7 scope link \n",
        "10.0.7.0/24 tos bulk dev ens7 scope link \n",
        "10.0.7.0/24 tos 16 dev ens7 scope link \n",
        "10.0.7.0/24 tos 0x08 dev ens7 scope link \n",
        "10.0.7.0/24 dev ens7 scope link \n",
    ] {
        assert_eq!(verbs("", other, &recorded), [Some("append")], "{other}");
    }
    for (other, verb) in [
        (
            "10.0.7.0/24 tos 0x10 dev ens7 scope link metric 5 \n",
            "replace",
        ),
        ("10.0.8.0/24 tos 0x10 dev ens7 scope link \n", "replace"),
        (
            "10.0.7.0/24 tos 0x10 dev ens7 table 7 scope link \n",
            "replace",
        ),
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
        "a record that holds a name, and one with no type of service"
    );
}

/// A route with a tunnel encapsulation holds every key of its destination
/// and is no route of the ENI, whatever the words behind its `encap` word
/// read as: the block prints in the route's own line, ahead of the route's
/// gateway and device, and some of its words read as the route's. Here a
/// tunnel's lower device is named `metric`, a name the reader takes behind
/// `link_dev`, so the route lists no metric of its own, and a tunnel's
/// `tos` reads as the route's type of service. Each route holds the
/// recorded key by its destination alone, whatever metric and device it
/// lists, and the recorded routes are appended behind it.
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
    // A record of an earlier admission rule can hold an encapsulated route, whose own words read as loosely.
    assert_eq!(
        verbs(
            "",
            "10.9.0.0/16 via 10.0.2.1 dev ens7 metric 7 \n",
            &[
                "10.9.0.0/16 encap mpls 100 via 10.0.1.1 metric 5",
                "10.9.0.0/16 via 10.0.1.1 metric 5"
            ]
        ),
        [Some("append"), Some("replace")],
        "a recorded route with an encapsulation, and the control without one"
    );
    // The reader takes the name behind each word of a block that names a device, a table or a program,
    // whatever the name spells. Behind a device's or a table's name `metric` the route reads, where its
    // last words would else read as a metric with no value. Behind a program's name `metric` the route
    // is marked, and the read refuses it as a route with a program's annotation. A block that ends at
    // the word names nothing and is no line the reader can read.
    let read = |complete: &str| {
        HostRoutes::read(&format!("{complete}{LINK_LINES}"), 6)
            .map(drop)
            .map_err(|error| (error.kind(), error.to_string().contains(ANNOTATED)))
    };
    let unreadable = Err((std::io::ErrorKind::InvalidData, false));
    let annotated = Err((std::io::ErrorKind::InvalidData, true));
    for (block, named) in [
        ("xfrm if_id 0x5 link_dev", Ok(())),
        ("seg6local action End.X nh6 fc00::1 oif", Ok(())),
        ("seg6local action End.X nh6 fc00::1 iif", Ok(())),
        ("seg6local action End.DT4 vrftable", Ok(())),
        ("seg6 mode encap segs 1 [ fc00::1 ] lookup", Ok(())),
        ("seg6local action End.BPF endpoint", annotated),
        ("bpf in", annotated),
        ("bpf out", annotated),
        ("bpf xmit", annotated),
    ] {
        assert_eq!(
            [
                read(&format!("10.9.0.0/16  encap {block} metric dev metric \n")),
                read(&format!("10.9.0.0/16  encap {block}\n")),
            ],
            [named, unreadable],
            "{block}"
        );
    }
}

/// What a refusal of the route read calls a route the reader marks as
/// holding a program's annotation.
const ANNOTATED: &str = "a route with a program's annotation";

/// What a refusal of the route read calls a line of the ENI's own listing
/// that the reader cannot read.
const UNREAD: &str = "a line of the device's own listing";

/// `ip` prints a program's annotation as it stands, with its spaces and its
/// newlines, so a release's route read takes no word of a route the reader
/// marks as holding one and refuses: the release fails at its `network`
/// step, behind the addresses and ahead of every route command, with the
/// record kept as the bind wrote it. The route stands in the complete
/// listing, as another device's route, as a device-less route and as a
/// route whose annotation holds a newline, so that its own words stand on
/// a second line; or in the ENI's own listing alone, as a listing of
/// several replies can leave it. The controls release: the same routes
/// with a tunnel encapsulation that names no program, or with none.
///
/// An annotation's newline can also end a line ahead of the program's
/// name, where the reader has no route to mark and cannot read the line,
/// and the words behind the newline then read as a route of the ENI: here
/// as the recorded prefix route, which the ENI does not hold, beside the
/// other device's route under its key. The read refuses the line it cannot
/// read, where a read that passed over it would leave the recorded route
/// with no command and the release `Ok`. Its controls: the same listing
/// with the name `audit` ahead of the newline, a route the reader marks,
/// and the listing with neither line, beside which the release appends the
/// recorded route.
#[test]
fn a_release_beside_a_route_with_a_program_s_annotation_fails_its_read_with_the_record_kept() {
    let released = |own: &str, host: &str| {
        released_beside(
            &format!("{PREFIX_ROUTE} \n{OWN_LOCAL}{own}"),
            &format!("{OWN_PREFIX}{host}"),
            &[],
        )
    };
    let refused = [
        (
            "",
            "10.60.0.0/16  encap bpf in audit out via 10.0.2.1 dev ens7 \n",
        ),
        (
            "",
            "blackhole 10.99.0.0/16 encap bpf in policy nexthop hook.o:[entry] src 10.0.1.5 \n",
        ),
        (
            "",
            "10.50.0.0/16  encap bpf in policy dev ens7\n10.99.0.0/16 table 7 hook.o via 10.0.2.1 dev ens7 src 10.0.1.5 \n",
        ),
        ("10.60.0.0/16  encap bpf xmit audit via 10.0.1.1 \n", ""),
        (
            "blackhole 10.99.0.0/16 encap seg6local action End.BPF endpoint audit \n",
            "",
        ),
    ];
    let failed = refused.map(|(own, host)| {
        let seen = released(own, host);
        let annotated = |error: &String| error.contains("InvalidData") && error.contains(ANNOTATED);
        seen.failed_ahead_of_the_routes() && seen.answer.as_ref().is_err_and(annotated)
    });
    assert_eq!(
        failed, [true; 5],
        "(another device's route, a device-less route and a route with a newline in the complete listing, \
         a route and a device-less route in the ENI's own listing) of {refused:#?}"
    );
    for (own, host) in [
        ("", "10.60.0.0/16  encap mpls 100 via 10.0.2.1 dev ens7 \n"),
        ("", "blackhole 10.99.0.0/16 src 10.0.1.5 \n"),
        (
            "",
            "10.50.0.0/16 dev ens7 scope link \n10.99.0.0/16 table 7 via 10.0.2.1 dev ens7 src 10.0.1.5 \n",
        ),
        ("10.60.0.0/16  encap mpls 100 via 10.0.1.1 \n", ""),
        ("blackhole 10.99.0.0/16 \n", ""),
    ] {
        let seen = released(own, host);
        assert_eq!(
            (seen.answer.clone(), seen.kept, seen.route_commands()),
            (Ok(()), false, vec![route("replace", PREFIX_ROUTE).as_str()]),
            "the ENI's own listing {own:?} and the complete listing {host:?}: {:?}",
            seen.runs
        );
    }
    let cut = |own: &str| released_beside(&format!("{own}{OWN_LOCAL}"), OTHER_PREFIX, &[]);
    let outcome = |seen: &Released| {
        let answer = match &seen.answer {
            Ok(()) => "released",
            Err(error) if !seen.failed_ahead_of_the_routes() || !error.contains("InvalidData") => {
                "another failure"
            }
            Err(error) if error.contains(UNREAD) => "an unread line",
            Err(error) if error.contains(ANNOTATED) => "an annotated route",
            Err(_) => "another refusal",
        };
        (answer, seen.kept, seen.route_commands().len())
    };
    let neither = cut("");
    assert_eq!(
        [
            outcome(&cut(&format!(
                "10.60.0.0/16  encap bpf in \n{PREFIX_ROUTE} \n"
            ))),
            outcome(&cut(&format!(
                "10.60.0.0/16  encap bpf in audit\n{PREFIX_ROUTE} \n"
            ))),
            outcome(&neither),
        ],
        [
            ("an unread line", true, 0),
            ("an annotated route", true, 0),
            ("released", false, 1),
        ],
        "(the release's answer, the record kept, its route commands) where the ENI's own listing holds: \
         a line that ends ahead of the program's name and the recorded route's words behind it, the same \
         with the name, neither line"
    );
    assert_eq!(
        neither.route_commands(),
        [route("append", PREFIX_ROUTE)],
        "{:?}",
        neither.runs
    );
}

/// A multipath route whose every next hop is on the ENI is the ENI's, and a
/// recorded route under its key is replaced, as on a host with no other
/// route. One with a next hop on another device, one whose next hops name
/// no device and one with a next hop on the ENI beside one that names no
/// device are not the ENI's, and the recorded route is appended.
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
        (
            "nexthop via 10.0.1.1 dev ens6 weight 1 \\\tnexthop via 10.0.1.2 weight 1",
            "append",
        ),
    ] {
        let other = format!("10.9.0.0/16 metric 5 \\\t{hops} \n");
        assert_eq!(verbs("", &other, &recorded), [Some(verb)], "{other}");
    }
}

/// A next hop is a `nexthop` word the reader takes as one. The same word
/// as a device's name, or as the name the host gives a protocol, a scope
/// or a realm, is that attribute's value and no next hop. A route of the
/// ENI that lists such a word is the ENI's, and so is a multipath route
/// with every next hop on the ENI and a realm of that name on one of them:
/// the recorded route under its key is replaced, as on a host with no
/// other route. The word stays what it stands for: a route of another
/// device named `nexthop` is that device's, and a route with that protocol
/// and a next hop that names no device is not the ENI's, and the recorded
/// route is appended.
#[test]
fn a_word_spelled_nexthop_that_is_an_attribute_s_value_counts_as_no_next_hop() {
    let read = |links: &str, complete: &str| {
        let output = format!("{complete}{OTHER_LOCAL}{links}");
        let host = HostRoutes::read(&output, 6).expect("the route read reads");
        verb_of(&host, "10.9.0.0/16 via 10.0.1.1 metric 5")
    };
    let eni_named = LINK_LINES.replace("6: ens6:", "6: nexthop:");
    let other_named = LINK_LINES.replace("7: ens7:", "7: nexthop:");
    let read: Vec<_> = [
        (
            eni_named.as_str(),
            "10.9.0.0/16 via 10.0.1.1 dev nexthop metric 5 \n",
        ),
        (
            LINK_LINES,
            "10.9.0.0/16 via 10.0.1.1 dev ens6 proto nexthop metric 5 \n",
        ),
        (
            LINK_LINES,
            "10.9.0.0/16 dev ens6 scope nexthop metric 5 \n",
        ),
        (
            LINK_LINES,
            "10.9.0.0/16 metric 5 \\\tnexthop via 10.0.1.1 realm nexthop dev ens6 weight 1 \\\tnexthop via 10.0.1.2 dev ens6 weight 1 \n",
        ),
        (
            other_named.as_str(),
            "10.9.0.0/16 via 10.0.2.1 dev nexthop metric 5 \n",
        ),
        (
            LINK_LINES,
            "10.9.0.0/16 proto nexthop metric 5 \\\tnexthop via 10.0.1.1 dev ens6 weight 1 \\\tnexthop via 10.0.1.2 weight 1 \n",
        ),
    ]
    .into_iter()
    .map(|(links, complete)| read(links, complete))
    .collect();
    assert_eq!(
        read,
        [
            Some("replace"),
            Some("replace"),
            Some("replace"),
            Some("replace"),
            Some("append"),
            Some("append"),
        ],
        "the ENI named `nexthop`, a protocol, a scope and a realm of that name, another device of that \
         name, and a next hop with no device behind such a protocol"
    );
}

/// `ip` prints a name that holds `@` as it prints a name with its lower
/// device behind it, so the link word `ens6@red` can spell the names
/// `ens6@red` and `ens6`. The ENI's name is its link line's whole word,
/// where no other link line's word can spell it. Beside a device whose
/// word is `ens6@red` or `ens6@blue@red`, a route under `ens6` is another
/// device's, and the recorded route is appended behind it; beside none,
/// and beside a device whose word `ens60@red` cannot spell the name, the
/// route is the ENI's and the recorded route is replaced. Where the ENI's
/// own link word holds `@`, or the character the tool's runner puts where
/// the output held bytes that are no UTF-8, the read takes no name out of
/// it and refuses, whatever the other link lines and the complete listing
/// hold.
#[test]
fn a_name_another_link_line_can_spell_tells_no_route_as_the_eni_s() {
    let read = |links: &str, complete: &str| {
        let output = format!("{complete}{OTHER_LOCAL}{links}");
        HostRoutes::read(&output, 6)
            .map(|host| verb_of(&host, PREFIX_ROUTE))
            .map_err(|error| error.kind())
    };
    let under = |name: &str| OTHER_PREFIX.replace("dev ens7", &format!("dev {name}"));
    let beside = |word: &str| LINK_LINES.replace("7: ens7:", &format!("7: {word}:"));
    assert_eq!(
        [
            read(LINK_LINES, &under("ens6")),
            read(&beside("ens6@red"), &under("ens6")),
            read(&beside("ens6@red"), ""),
            read(&beside("ens6@blue@red"), &under("ens6")),
            read(&beside("ens60@red"), &under("ens6")),
        ],
        [
            Ok(Some("replace")),
            Ok(Some("append")),
            Ok(Some("replace")),
            Ok(Some("append")),
            Ok(Some("replace")),
        ],
        "the ENI's plain word beside no other word that spells it, beside two that do, and beside one \
         that does not"
    );
    let refused = Err(std::io::ErrorKind::InvalidData);
    let alone = LINK_LINES.replace("6: ens6:", "6: data@blue:");
    let beside = alone.replace("7: ens7:", "7: data:");
    assert_eq!(
        [
            read(&beside, &under("data")),
            read(&beside, &under("data@blue")),
            read(&beside, ""),
            read(&alone, &under("data")),
            read(&alone, &under("data@blue")),
            read(&alone.replace("7: ens7:", "7: data@red:"), &under("data")),
            read(
                &alone.replace("7: ens7:", "7: data@blue@red:"),
                &under("data@blue")
            ),
        ],
        [refused; 7],
        "the ENI's link word holds an at sign"
    );
    let undecoded = LINK_LINES
        .replace("6: ens6:", "6: ens\u{fffd}:")
        .replace("7: ens7:", "7: ens\u{fffd}:");
    assert_eq!(
        [
            read(&undecoded, &under("ens\u{fffd}")),
            read(&undecoded, ""),
            read(
                &LINK_LINES.replace("6: ens6:", "6: ens\u{fffd}:"),
                &under("ens\u{fffd}")
            ),
        ],
        [refused; 3],
        "the ENI's link word holds the replacement character, beside another such word and alone"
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
        HostRoutes::read(&format!("{OTHER_PREFIX}{links}"), 6)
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
            read(&LINK_LINES.replace("altname enp0s7", "alias backup altname if6")),
        ],
        [
            Ok(()),
            Err(std::io::ErrorKind::NotFound),
            Err(std::io::ErrorKind::NotFound),
            Err(std::io::ErrorKind::NotFound),
            Ok(()),
        ],
        "the last is the words `altname if6` inside another device's alias, which name no altname"
    );
}

/// `ip` ends each field of a link line with one backslash where another
/// field follows, and the kernel takes a backslash in an alternative name.
/// A device whose alternative name is `if6` and a backslash of its own
/// holds another word than `if6`: in the middle of its line, where the
/// word ends in the name's backslash and the field's, and as the line's
/// last word, which is the name as it stands. The read goes on beside
/// that device. The controls, the plain name `if6` in each place, fail the
/// read as `NotFound`.
#[test]
fn an_altname_that_ends_in_a_backslash_of_its_own_is_not_the_word_without_it() {
    let read = |altnames: &str| {
        let links = LINK_LINES.replace("altname enp0s7", altnames);
        assert_ne!(links, LINK_LINES, "premise: the altnames stand on ens7");
        HostRoutes::read(&format!("{OTHER_PREFIX}{links}"), 6)
            .map(drop)
            .map_err(|error| error.kind())
    };
    let held = Err(std::io::ErrorKind::NotFound);
    assert_eq!(
        [
            read("altname if6\\\\    altname enp0s7"),
            read("altname if6\\"),
            read("altname if6\\    altname enp0s7"),
            read("altname if6"),
        ],
        [Ok(()), Ok(()), held, held],
        "(the name with its own backslash ahead of another field, the same as the line's last word, \
         the plain name ahead of another field, the plain name as the last word)"
    );
}

/// A refusal of the read names the read, the ENI's interface index, what
/// it refused and the head of the refused line, 240 characters at most: a
/// multipath route's line can run to kilobytes.
#[test]
fn a_refusal_of_the_route_read_names_the_read_the_index_and_the_head_of_its_line() {
    let unreadable = format!("10.0.9.0/24 {}metric", "proto x ".repeat(100));
    let output = format!("{OTHER_PREFIX}{unreadable}\n{LINK_LINES}");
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
    let head: String = unreadable.chars().take(240).collect();
    let longer: String = unreadable.chars().take(241).collect();
    assert!(
        unreadable.len() > 800 && text.contains(&head) && !text.contains(&longer),
        "the refusal shows the first 240 characters of a line of {} bytes: {text}",
        unreadable.len()
    );
}

/// The read takes its output as the ENI's own routes, then the complete
/// listing, then the link lines, and the ENI's name from the one link line
/// its index leads. `ip` prints a link's alias as it stands, so a newline in
/// one starts a line of the alias's own words. A second line led by the
/// ENI's index, ahead of the ENI's own or behind it, a line behind the
/// first link line that no index leads, as a route line there is, and a
/// line led by an index
/// that names no device, the ENI's own or one behind the link lines, each
/// fail the read as
/// `InvalidData`, where the first would name another device as the ENI and
/// the others would pass for link lines or for routes. A link line whose name is empty,
/// `6: :`, names no device either, the ENI's own or another device's: the
/// kernel gives no device an empty name.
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
        (format!("{OTHER_PREFIX}{LINK_LINES}"), Ok(())),
        (
            format!("{OTHER_PREFIX}{LINK_LINES}6: ens7: y\n"),
            Err(std::io::ErrorKind::InvalidData),
        ),
        (
            format!("{OTHER_PREFIX}{aliased}"),
            Err(std::io::ErrorKind::InvalidData),
        ),
        (
            format!("{LINK_LINES}{OTHER_PREFIX}"),
            Err(std::io::ErrorKind::InvalidData),
        ),
        (
            format!("{OTHER_PREFIX}{LINK_LINES}{OTHER_PREFIX}"),
            Err(std::io::ErrorKind::InvalidData),
        ),
        (
            format!("{OTHER_PREFIX}{LINK_LINES}9: 10.0.9.0/24 metric\n"),
            Err(std::io::ErrorKind::InvalidData),
        ),
        (
            format!(
                "{OTHER_PREFIX}{}",
                LINK_LINES.replace("6: ens6: <", "6: ens6 <")
            ),
            Err(std::io::ErrorKind::InvalidData),
        ),
        (
            format!(
                "{OTHER_PREFIX}{}",
                LINK_LINES.replace("6: ens6: <", "6: : <")
            ),
            Err(std::io::ErrorKind::InvalidData),
        ),
        (
            format!(
                "{OTHER_PREFIX}{}",
                LINK_LINES.replace("7: ens7: <", "7: : <")
            ),
            Err(std::io::ErrorKind::InvalidData),
        ),
    ] {
        assert_eq!(read(&output), answer, "{output}");
    }
}

/// The release's first listing shows `first`; the route read uses
/// `read` for its link lines. The tuple reports, in order: a refusal of
/// the device at the index with the bind record intact and only listing
/// commands run, such a refusal ahead of the routes, `Ok` with the record
/// removed, and the
/// route command lines. The refusal is `NotFound` at the `network`
/// step for another MAC or another link type than the record's, and
/// `InvalidData` there for a first listing whose device at the index has
/// no hardware address.
fn released_over_links(first: &[Link], read: &str) -> (bool, bool, bool, Vec<String>) {
    let seen = released_after("", |outputs| {
        outputs.insert(
            OWN_ROUTES.into(),
            Some(format!("{PREFIX_ROUTE} \n{OWN_LOCAL}")),
        );
        outputs.insert(HOST_ROUTES.into(), Some(OTHER_LOCAL.into()));
        outputs.insert(fake_links::LINKS.into(), Some(fake_links::json(first)));
        outputs.insert(LINKS.into(), Some(read.into()));
    });
    let another = (seen.answer.as_ref()).is_err_and(|error| {
        let mac = error.contains("NotFound") && error.contains("another MAC than the recorded one");
        let unaddressed = error.contains("InvalidData") && error.contains("Member(\"address\")");
        error.contains("step: \"network\"") && (mac || unaddressed)
    });
    let wrote = (seen.runs.iter()).any(|run| !lists(run));
    (
        another && seen.kept && seen.intact && !wrote,
        another && seen.failed_ahead_of_the_routes(),
        seen.answer.is_ok() && !seen.kept,
        (seen.route_commands().into_iter())
            .map(str::to_owned)
            .collect(),
    )
}

/// A release names the ENI by its interface index, which is the ENI's only
/// while the ENI stays registered in its network namespace: the kernel
/// gives a freed index to another device. Each link listing of a release
/// shows the device at the index with its hardware address, and the
/// release holds that device to the recorded MAC. Where the listing ahead
/// of its first command shows another address at the index, the release
/// fails at its `network` step as `NotFound` before any command; where
/// the route read's link lines do, it fails there behind the addresses
/// and ahead of every route command. The record stays in both. A rename
/// keeps the index and the address: the control lists the ENI under
/// another name in both listings, and the release replaces the recorded
/// route and removes the record.
#[test]
fn a_release_holds_the_link_line_of_its_index_to_the_recorded_mac() {
    let mac = "link/ether 0a:11:22:33:44:55";
    let swapped = LINK_LINES.replace(mac, "link/ether 0a:99:99:99:99:99");
    let renamed = LINK_LINES.replace("6: ens6:", "6: eth9:");
    assert!(swapped != LINK_LINES && renamed != LINK_LINES, "premise");
    let first_swapped = first_with(Link::ether(6, "ens6", "0a:99:99:99:99:99"));
    let first_renamed = first_with(Link::ether(6, "eth9", ENI_MAC));
    let replaced = vec![route("replace", PREFIX_ROUTE)];
    assert_eq!(
        [
            released_over_links(&first_swapped, LINK_LINES),
            released_over_links(&first_links(), &swapped),
            released_over_links(&first_links(), LINK_LINES),
            released_over_links(&first_renamed, &renamed),
        ],
        [
            (true, false, false, vec![]),
            (false, true, false, vec![]),
            (false, false, true, replaced.clone()),
            (false, false, true, replaced),
        ],
        "(failed before any command for the MAC, failed ahead of the routes for the MAC, ended Ok with \
         the record removed, the route commands) with another MAC at the index in the first listing, \
         in the route read's link lines, in neither, and with the ENI renamed in both"
    );
}

/// Link lines in the `ip -o link show` format for an IP-in-IP tunnel and
/// a TUN device at the ENI's index. Each alias reads
/// `link/ether 0a:11:22:33:44:55`, the ENI's recorded MAC.
const OTHER_TYPES: [&str; 2] = [
    "6: t0@NONE: <POINTOPOINT,NOARP> mtu 1480 qdisc noop state DOWN mode DEFAULT group default qlen 1000\\    link/ipip 10.0.0.1 peer 10.0.0.2\\    alias link/ether 0a:11:22:33:44:55\n",
    "6: tun0: <POINTOPOINT,MULTICAST,NOARP> mtu 1500 qdisc noop state DOWN mode DEFAULT group default qlen 500\\    link/none \\    alias link/ether 0a:11:22:33:44:55\n",
];

/// [`LINK_LINES`] with `line` replacing the ENI's link line.
fn links_showing(line: &str) -> String {
    LINK_LINES
        .split_inclusive('\n')
        .map(|own| if own.starts_with("6: ") { line } else { own })
        .collect()
}

/// The devices of [`OTHER_TYPES`] as a first listing shows them: an
/// IP-in-IP tunnel, whose address is its local IPv4 address, and a TUN
/// device, which has no hardware address. Each alias reads
/// `link/ether 0a:11:22:33:44:55`.
fn other_types() -> [Link; 2] {
    let alias = format!("link/ether {ENI_MAC}");
    let tunnel = Link {
        kind: "ipip".to_owned(),
        ..Link::ether(6, "t0", "10.0.0.1")
    };
    let tun = Link {
        kind: "none".to_owned(),
        address: None,
        ..Link::ether(6, "tun0", "")
    };
    [tunnel.alias(&alias), tun.alias(&alias)]
}

/// The MAC check requires `ether` as the link type of the device at the
/// index and the recorded MAC as its address: in the first listing the
/// members `link_type` and `address` of its object, and in the route
/// read's lines `link/ether` in the line's link-type field and
/// the recorded MAC in the next word.
#[test]
fn a_link_of_another_type_at_the_index_fails_a_release_whatever_its_alias_holds() {
    let [tunnel, tun] = OTHER_TYPES.map(links_showing);
    let [first_tunnel, first_tun] = other_types().map(first_with);
    let aliased = format!("alias link/ether {ENI_MAC}\n");
    assert!(
        OTHER_TYPES.iter().all(|line| line.ends_with(&aliased))
            && [&tunnel, &tun]
                .iter()
                .all(|links| links.lines().count() == 3 && **links != LINK_LINES),
        "premise: each line stands in place of the ENI's, and its alias holds the recorded MAC"
    );
    assert_eq!(
        [
            released_over_links(&first_tunnel, LINK_LINES),
            released_over_links(&first_tun, LINK_LINES),
            released_over_links(&first_links(), &tun),
        ],
        [
            (true, false, false, vec![]),
            (true, false, false, vec![]),
            (false, true, false, vec![]),
        ],
        "(failed for the MAC with the record intact and only listings run, failed for the MAC ahead of \
         the routes, ended Ok with the record removed, the route commands) with the tunnel in the initial \
         listing, the TUN device there, and the TUN device in the route read's link lines"
    );
}

/// The MAC check reads the ENI's link type and address and
/// passes over the alias text. With the alias
/// `link/ether 0a:99:99:99:99:99` on the ENI in both listings,
/// the release replaces the recorded route and removes the record.
#[test]
fn an_ethernet_link_at_the_index_passes_a_release_whatever_its_alias_holds() {
    let own = format!("link/ether {ENI_MAC} brd ff:ff:ff:ff:ff:ff");
    let aliased = LINK_LINES.replace(
        &format!("{own}\n"),
        &format!("{own}\\    alias link/ether 0a:99:99:99:99:99\n"),
    );
    assert_ne!(
        aliased, LINK_LINES,
        "premise: the alias stands on the ENI's line"
    );
    let first = first_with(Link::ether(6, "ens6", ENI_MAC).alias("link/ether 0a:99:99:99:99:99"));
    assert_eq!(
        released_over_links(&first, &aliased),
        (false, false, true, vec![route("replace", PREFIX_ROUTE)]),
        "(failed for the MAC with the record intact and only listings run, failed for the MAC ahead of \
         the routes, ended Ok with the record removed, the route commands)"
    );
}

/// `ip -o` prints a device group's name in the link header, ahead of the
/// link-type field, and the first listing holds it as a member of its
/// own: a group named as a link type names none.
#[test]
fn an_ethernet_link_at_the_index_passes_a_release_whatever_its_group_is_named() {
    let grouped = LINK_LINES.replace(
        "6: ens6: <BROADCAST,MULTICAST,UP,LOWER_UP> mtu 9001 qdisc mq state UP mode DEFAULT group default",
        "6: ens6: <BROADCAST,MULTICAST,UP,LOWER_UP> mtu 9001 qdisc mq state UP mode DEFAULT group link/uplink",
    );
    assert_eq!(
        grouped
            .matches("group link/uplink qlen 1000\\    link/ether 0a:11:22:33:44:55")
            .count(),
        1,
        "premise: the group's name stands on the ENI's line"
    );
    let first_grouped = first_with(Link {
        group: "link/uplink".to_owned(),
        ..Link::ether(6, "ens6", ENI_MAC)
    });
    let replaced = vec![route("replace", PREFIX_ROUTE)];
    assert_eq!(
        [
            released_over_links(&first_grouped, LINK_LINES),
            released_over_links(&first_links(), &grouped),
        ],
        [
            (false, false, true, replaced.clone()),
            (false, false, true, replaced),
        ],
        "(failed for the MAC with the record intact and only listings run, failed for the MAC ahead of \
         the routes, ended Ok with the record removed, the route commands) with the ENI in the group \
         link/uplink in the initial listing, and in the route read's link lines"
    );
}

#[test]
fn a_release_whose_record_holds_no_route_fails_the_mac_check_of_its_route_read() {
    let address = "ip addr replace 10.0.1.5/24 brd 10.0.1.255 metric 1003 dev if6";
    let released = |read: String| {
        let (fixture, metadata) = with_secondary();
        let binder = new_binder(&fixture);
        (binder.kernel.outputs.borrow_mut()).insert(CAPTURED_ROUTES.into(), Some(OWN_LOCAL.into()));
        let bound = bind_eni(&binder, None, &metadata).expect("premise: the bind succeeds");
        let record = mappings_path(&fixture.state_dir());
        let written = std::fs::read(&record).expect("premise: the bind wrote its record");
        let mut outputs = binder.kernel.outputs.borrow_mut();
        outputs.insert(OWN_ROUTES.into(), Some(OWN_LOCAL.into()));
        outputs.insert(HOST_ROUTES.into(), Some(OTHER_LOCAL.into()));
        outputs.insert(
            fake_links::LINKS.into(),
            Some(fake_links::json(&first_links())),
        );
        outputs.insert(LINKS.into(), Some(read));
        drop(outputs);
        binder.kernel.runs.borrow_mut().clear();
        let answer = binder.release(&[]).map_err(|error| format!("{error:?}"));
        let runs = binder.kernel.runs.borrow();
        let another = answer.as_ref().is_err_and(|error| {
            error.contains("step: \"network\"")
                && error.contains("NotFound")
                && error.contains("another MAC than the recorded one")
        });
        (
            bound.eni.map(|eni| eni.net.routes),
            another,
            answer.is_ok(),
            std::fs::read(&record).ok().map(|kept| kept == written),
            runs.iter().any(|run| run == address),
            (runs.iter())
                .filter(|run| run.starts_with("ip route ") && !lists(run))
                .count(),
        )
    };
    assert_eq!(
        [
            released(LINK_LINES.to_owned()),
            released(links_showing(OTHER_TYPES[1])),
        ],
        [
            (Some(vec![]), false, true, None, true, 0),
            (Some(vec![]), true, false, Some(true), true, 0),
        ],
        "(the recorded routes, failed for the MAC at the network step, ended Ok, the record's bytes \
         are the bind's or the record is gone, the address replayed, the route commands) with the ENI's \
         own line and with the TUN device in the route read's link lines"
    );
}

/// Bind rollback and release share the network restoration function.
/// After unbinding the ENI from `ena`, the bind fails to write the ENI
/// to `vfio-pci`. With the ENI itself at the index in the rollback's first
/// listing, the rollback runs commands that name `if6` and removes the
/// record, and the bind returns the driver-step error. With an IP-in-IP
/// tunnel or a TUN device at the index whose alias reads
/// `link/ether 0a:11:22:33:44:55`, the rollback returns the ENI to `ena`
/// and fails the MAC check: the bind returns `Unrestored` with the
/// driver-step error and the `network` step's refusal, `NotFound` for the
/// tunnel and `InvalidData` for the TUN device, which has no hardware
/// address, keeps the
/// record, and only listings name `if6`.
#[test]
fn a_link_of_another_type_at_the_index_fails_a_bind_s_rollback_whatever_its_alias_holds() {
    let rolled_back = |first: &[Link]| {
        let (fixture, metadata) = with_secondary();
        let binder = new_binder(&fixture);
        (binder.kernel.outputs.borrow_mut())
            .insert(fake_links::LINKS.into(), Some(fake_links::json(first)));
        binder.kernel.fail.replace(Some("vfio-pci/bind"));
        let answer = bind_eni(&binder, None, &metadata);
        let refused = |error: &std::io::Error| {
            let text = error.to_string();
            let mac = error.kind() == std::io::ErrorKind::NotFound
                && text.contains("another MAC than the recorded one");
            let unaddressed =
                error.kind() == std::io::ErrorKind::InvalidData && text.contains("lacks `address`");
            mac || unaddressed
        };
        let unrestored = match &answer {
            Err(BindError::Unrestored(failures)) => matches!(
                &**failures,
                (
                    BindError::Step { step: "bind", .. },
                    BindError::Step { step: "network", error: Some(error), .. },
                ) if refused(error)
            ),
            _ => false,
        };
        let runs = binder.kernel.runs.borrow();
        let wrote = (runs.iter())
            .any(|run| run.split_whitespace().any(|word| word == "if6") && !lists(run));
        (
            unrestored,
            matches!(&answer, Err(BindError::Step { step: "bind", .. })),
            mappings_path(&fixture.state_dir()).exists(),
            observed(&fixture, ENI_BDF).0,
            wrote,
        )
    };
    let [tunnel, tun] = other_types().map(first_with);
    let ena = Some("ena".to_owned());
    assert_eq!(
        [
            rolled_back(&first_links()),
            rolled_back(&tunnel),
            rolled_back(&tun)
        ],
        [
            (false, true, false, ena.clone(), true),
            (true, false, true, ena.clone(), false),
            (true, false, true, ena, false),
        ],
        "(the bind answers Unrestored with its driver step and the network step's refusal of the device \
         at the index, the bind answers its driver step alone, the record kept, the ENI's driver, a \
         command ran on the index) with the ENI itself, the tunnel and the TUN device in the rollback's \
         first listing"
    );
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
    // The bind's captures read the complete listing `captures` times, each with no route of another device
    // beside the local-table entry of the ENI's address.
    binder.kernel.queued.borrow_mut().insert(
        HOST_ROUTES.into(),
        std::iter::repeat_n(Some(ENS6_LOCAL.to_owned()), captures).collect(),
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
