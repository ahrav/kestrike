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
//! it does not. The listing holds a value under the name the host's files
//! give it, which a record does not, so for a route under such a name the
//! release asks the ENI's listing once more by numbers.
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
use super::fixture::{ENI_BDF, ENI_MAC, ENS6_LOCAL, FakeKernel, ROUTE_READ};
use super::host::Kernel;
use super::listing;
use super::replay_control::lists;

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
/// The host's links at a release, in each of its two listings.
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
/// The fixture's three interfaces as each link listing of a release shows
/// them.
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

/// [`first_links`] with the device at `index` named `name`.
fn links_naming(index: u32, name: &str) -> Vec<Link> {
    let mut links = first_links();
    for link in links.iter_mut().filter(|link| link.index == index) {
        name.clone_into(&mut link.name);
    }
    links
}

/// The route read of the fixture's ENI, at the interface index 6, of the
/// route listings `routes` beside a link listing that shows `links`: the
/// name the listing gives the device at the index tells its routes, as in
/// a release.
fn read_beside<'o>(routes: &'o str, links: &[Link]) -> std::io::Result<HostRoutes<'o>> {
    let printed = fake_links::json(links);
    let [devices] = listing::arrays(&printed)?;
    let listed = listing::links(&devices)?;
    let own = listing::device_at(&listed, 6)?;
    HostRoutes::read(routes, 6, listing::sole_name(&listed, own))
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
    released_through(captured, |kernel| script(&mut kernel.outputs.borrow_mut()))
}

/// [`released_after`] with no captured route, on a host whose link listing
/// shows `first` ahead of the release's first command and `read` in its
/// route read.
fn released_listing(
    first: &[Link],
    read: &[Link],
    script: impl FnOnce(&mut HashMap<String, Option<String>>),
) -> Released {
    released_through("", |kernel| {
        let first = [Some(fake_links::json(first))].into();
        kernel.queued.borrow_mut().insert(LINKS.into(), first);
        let mut outputs = kernel.outputs.borrow_mut();
        outputs.insert(LINKS.into(), Some(fake_links::json(read)));
        script(&mut outputs);
    })
}

/// Binds as [`released_after`] states, lets `script` change the fake
/// kernel, and releases the ENI.
fn released_through(captured: &str, script: impl FnOnce(&FakeKernel)) -> Released {
    released_over(captured, None, script)
}

/// [`released_through`], with the routes of the record the bind wrote
/// replaced by `recorded` where it is given: the record of an earlier
/// build, which held a route in the words its host's listing printed.
fn released_over(
    captured: &str,
    recorded: Option<&[&str]>,
    script: impl FnOnce(&FakeKernel),
) -> Released {
    let (fixture, metadata) = with_secondary();
    let binder = new_binder(&fixture);
    binder.kernel.outputs.borrow_mut().insert(
        CAPTURED_ROUTES.into(),
        Some(format!("{PREFIX_ROUTE} \n{captured}")),
    );
    super::fake_routes4::list(&binder.kernel);
    let mut bound = bind_eni(&binder, None, &metadata).expect("premise: the bind succeeds");
    if let Some(recorded) = recorded {
        let net = &mut bound.eni.as_mut().expect("the ENI's binding").net;
        net.routes = recorded.iter().map(|route| (*route).to_owned()).collect();
        (bound.write(&mappings_path(&fixture.state_dir()))).expect("the record");
    }
    script(&binder.kernel);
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
/// and the address, and the route read, and starts no
/// `ip` process behind
/// the read. The route read is two entries of the fake kernel's count of
/// processes: its two route listings, which the fake answers as one read
/// where the system kernel starts a process for each, and its link
/// listing. The kernel refuses a replace and an append of either route in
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
        (Ok(()), false, vec![], 5),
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
        released_through("", |kernel| {
            // The link listing ahead of the first command prints as the fixture lists it, so a link
            // listing that fails is the route read's.
            let first = [Some(fake_links::json(&kernel.links()))].into();
            kernel.queued.borrow_mut().insert(LINKS.into(), first);
            let mut outputs = kernel.outputs.borrow_mut();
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

/// A line of the route listings that an index leads, as a link line is,
/// is no line a route command prints, and the route read refuses it by
/// that name. The complete listing holds such a line behind its routes:
/// the release ends at the `network` step with the reader's `InvalidData`
/// and the record kept as the bind wrote it, behind its address and ahead
/// of every route command. The control releases beside the same listings
/// without the line, replaces its recorded route and removes the record.
/// A release whose read passed over the line, or refused it only as a
/// line it could not read, fails here.
#[test]
fn a_line_an_index_leads_fails_a_release_at_its_network_step_ahead_of_every_route_command() {
    let own = format!("{PREFIX_ROUTE} \n{OWN_LOCAL}");
    let host = format!(
        "{OWN_PREFIX}10.0.2.0/24 dev ens7 proto kernel scope link src 10.0.2.7 metric 1003 \n"
    );
    let control = released_beside(&own, &host, &[]);
    assert_eq!(
        (
            control.answer.clone(),
            control.kept,
            control.route_commands()
        ),
        (Ok(()), false, vec![route("replace", PREFIX_ROUTE).as_str()]),
        "premise: the release beside these listings replaces its route: {:?}",
        control.runs
    );
    let led = format!("{host}6: ens6: <BROADCAST,MULTICAST,UP,LOWER_UP> mtu 9001\n");
    let seen = released_beside(&own, &led, &[]);
    assert!(
        seen.failed_ahead_of_the_routes()
            && (seen.answer.as_ref())
                .is_err_and(|error| error.contains("InvalidData")
                    && error.contains("a line an index leads")),
        "{:?} behind {:?}",
        seen.answer,
        seen.runs
    );
}

/// The tool runner captures 1 MiB of a tool's standard output and stops a
/// tool that prints more. A route read prints each of its two listings
/// from a process of its own, so each listing has that bound to itself.
/// The complete listing holds host routes of the second interface until
/// it has passed 1 MiB by itself: the release ends at the `network` step
/// with the run's `FileTooLarge` and the record kept as the bind wrote it,
/// behind its address and ahead of every route command. The control's
/// complete listing is one route shorter and ends inside the bound, while
/// the two listings together pass it: the same release reads both,
/// replaces its recorded route and removes the record. A runner that
/// captured more than 1 MiB of a tool's output, a release that went on
/// behind the failed read, or a route read that held its two listings to
/// one bound fails here. Only the settled read gives each listing a bound
/// of its own:
/// a plain run of the program is one process, so the control's two
/// listings, fed to a plain run as two lines, fail it as `FileTooLarge`.
#[test]
fn a_route_listing_past_the_bound_of_a_tool_run_fails_the_network_step_with_the_record_kept() {
    /// What the tool runner captures of a tool's standard output.
    const BOUND: usize = 1 << 20;
    /// The bytes of one filler route.
    const LINE: usize = 36;
    let own = format!("{PREFIX_ROUTE} \n{OWN_LOCAL}");
    let head = format!(
        "{OWN_PREFIX}10.0.2.0/24 dev ens7 proto kernel scope link src 10.0.2.7 metric 1003 \n"
    );
    // Host routes of the second interface, each of one length.
    let filler = |count: usize| -> String {
        (0..count)
            .map(|at| {
                let (first, second, third) = (at / 10_000, at / 100 % 100, at % 100);
                format!(
                    "10.{}.{}.{} dev ens7 scope link \n",
                    100 + first,
                    100 + second,
                    100 + third
                )
            })
            .collect()
    };
    let inside = (BOUND - head.len()) / LINE;
    let released = |routes: usize| {
        let host = format!("{head}{}", filler(routes));
        (host.len(), released_beside(&own, &host, &[]))
    };
    let (printed, control) = released(inside);
    assert!(
        printed <= BOUND && printed + LINE > BOUND && own.len() + printed > BOUND,
        "premise: the control's complete listing ends inside the bound, less than one route short of \
         it, and the two listings together pass it: {printed} beside {}",
        own.len()
    );
    assert_eq!(
        (
            control.answer.clone(),
            control.kept,
            control.route_commands()
        ),
        (Ok(()), false, vec![route("replace", PREFIX_ROUTE).as_str()]),
        "the release beside two listings that each end inside the bound and together pass it reads \
         both and replaces its route"
    );
    let (printed, seen) = released(inside + 1);
    assert!(
        printed > BOUND,
        "premise: the complete listing passes the bound by itself: {printed}"
    );
    assert!(
        seen.failed_ahead_of_the_routes()
            && (seen.answer.as_ref()).is_err_and(|error| error.contains("FileTooLarge")),
        "{:?} behind {} command lines",
        seen.answer,
        seen.runs.len()
    );
    let (fixture, _metadata) = with_secondary();
    let binder = new_binder(&fixture);
    let kernel = &binder.kernel;
    for (listing, printed) in [
        (OWN_ROUTES, own.clone()),
        (HOST_ROUTES, format!("{head}{}", filler(inside))),
    ] {
        let mut outputs = kernel.outputs.borrow_mut();
        outputs.insert(listing.into(), Some(printed));
    }
    let commands = [OWN_ROUTES, HOST_ROUTES].map(|line| line.trim_start_matches("ip -4 -o "));
    let plain = kernel.run("ip", &["-4", "-o"], &format!("{}\n", commands.join("\n")));
    assert!(
        (plain.as_ref()).is_err_and(|error| error.kind() == std::io::ErrorKind::FileTooLarge),
        "a plain run that prints the control's two listings is one process past the bound: {:?}",
        plain.map(|printed| printed.len())
    );
}

/// A route read whose link listing shows no device at the ENI's interface
/// index leaves the ENI's routes in the complete listing untold from
/// another device's, and fails the `network` step as `NotFound` ahead of
/// every route command: a listing of the other devices alone, and an
/// empty listing, as a reply lost whole leaves it.
#[test]
fn a_route_read_whose_link_listing_holds_no_device_at_the_index_fails_the_network_step_ahead_of_the_routes()
 {
    let others: Vec<Link> = (first_links().into_iter())
        .filter(|link| link.index != 6)
        .collect();
    for links in [others, Vec::new()] {
        let seen = released_listing(&first_links(), &links, |_| {});
        assert!(
            seen.failed_ahead_of_the_routes()
                && (seen.answer.as_ref())
                    .is_err_and(|error| error.contains("NotFound") && error.contains("Absent(6)")),
            "the links {links:?}: {:?} behind {:?}",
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
    super::fake_routes4::list(&binder.kernel);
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

/// Each of the route read's two route listings has a process and the
/// bound of a tool run to itself, and the link listing behind them runs
/// in a process of its own: no run of a release asks for a bound wider
/// than a tool run's.
#[test]
fn every_run_of_a_release_keeps_the_one_bound_of_a_tool_run() {
    let seen = released_beside(
        &format!("{PREFIX_ROUTE} \n{OWN_LOCAL}"),
        &format!("{OTHER_PREFIX}{OWN_PREFIX}"),
        &[],
    );
    assert_eq!(seen.answer, Ok(()), "{:?}", seen.runs);
    assert!(
        seen.wide.is_empty() && seen.runs[seen.runs.len() - 3..] == ROUTE_READ,
        "(the runs asked for with a bound of their own) {:?} of {:?}",
        seen.wide,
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
        let routes = format!("{own}{complete}");
        let host = read_beside(&routes, &first_links()).expect("the route read reads");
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
/// printed `own` and `complete` beside the fixture's links.
fn verbs(own: &str, complete: &str, recorded: &[&str]) -> Vec<Option<&'static str>> {
    let routes = format!("{own}{complete}{OTHER_LOCAL}");
    let host = read_beside(&routes, &first_links()).expect("the route read reads");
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

/// Release preserves a recorded route when the ENI lists its recorded attributes, even if another device
/// lists a route with the same key.
#[test]
fn a_route_an_earlier_capture_recorded_stands_on_the_eni_in_its_recorded_words() {
    for recorded in [
        "10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003 realm 010",
        "10.0.1.0/24 proto kernel scope 0253 src 10.0.1.5 metric 1003",
        "10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003 hoplimit 300",
    ] {
        let own = format!("{recorded} \n");
        assert_eq!(verbs(&own, OTHER_PREFIX, &[recorded]), [None], "{recorded}");
    }
}

/// The ENI's own routes at a release, listed by its interface index with
/// each value as its number.
const OWN_NUMBERS: &str = "ip -4 -o -N route show table all dev if6";
/// A route of the ENI through the subnet's router as a capture records it
/// under the protocol 231, which the fixture's host names `x` and `ip`
/// holds no name for, and the route under that name as the host's own
/// listing prints it.
const NUMBERED_ROUTE: &str = "10.9.0.0/16 via 10.0.1.1 proto 231";
const NAMED_ROUTE: &str = "10.9.0.0/16 via 10.0.1.1 proto x";

/// A record holds a route's values as a capture writes them, a protocol
/// under the number where `ip` holds no name for it, and the listing a
/// release reads holds them under the names of the host's files. Behind
/// a first run of a release that replayed the route, it stands on the ENI
/// as `proto x` beside the record's `proto 231`, and the second interface
/// holds a route under its key: the kernel refuses a replace and an
/// append of the recorded route there. The release asks the ENI's
/// listing once more, by numbers, finds the recorded route in it, runs no
/// route command and removes the record. A release that held the recorded
/// words against the printed listing alone would append the route that
/// stands, and fail at its `network` step on each run while the other
/// device's route stands.
///
/// The second row is the other side: the ENI's listing holds a route of
/// that key under another name of the host, `a`, the protocol 230. By the
/// numbers it is another route, and the release appends the recorded one,
/// which the kernel takes.
///
/// The third row is a record of an earlier build, which holds the route
/// as `proto x`, the word its host's listing printed. The ENI's printed
/// listing holds those words, so the route gets no command by that
/// listing, and the release asks for none by numbers.
#[test]
fn a_recorded_route_that_stands_under_a_host_s_name_of_its_protocol_gets_no_command() {
    let other = "10.9.0.0/16 via 10.0.1.1 dev ens7 \n";
    let numbers = |protocol: u32| {
        format!(
            "10.0.1.0/24 proto 2 scope 253 src 10.0.1.5 metric 1003 \n\
             10.9.0.0/16 via 10.0.1.1 proto {protocol} \n\
             local 10.0.1.5 table 255 proto 2 scope 254 src 10.0.1.5 \n\
             broadcast 10.0.1.255 table 255 proto 2 scope 253 src 10.0.1.5 \n"
        )
    };
    let released = |recorded: Option<&[&str]>, named: &str, protocol: u32, refused: &[String]| {
        released_over(&format!("{NAMED_ROUTE} \n"), recorded, |kernel| {
            let mut outputs = kernel.outputs.borrow_mut();
            outputs.insert(
                OWN_ROUTES.into(),
                Some(format!("{PREFIX_ROUTE} \n{named} \n{OWN_LOCAL}")),
            );
            outputs.insert(
                HOST_ROUTES.into(),
                Some(format!(
                    "{OTHER_PREFIX}{OWN_PREFIX}{other}10.9.0.0/16 via 10.0.1.1 dev ens6 proto x \n"
                )),
            );
            outputs.insert(OWN_NUMBERS.into(), Some(numbers(protocol)));
            for command in refused {
                outputs.insert(command.clone(), None);
            }
        })
    };
    // The kernel refuses both verbs for the route that stands, in the record's spelling and in
    // the host's.
    let refused: Vec<String> = [NUMBERED_ROUTE, NAMED_ROUTE]
        .iter()
        .flat_map(|recorded| ["replace", "append"].map(|verb| route(verb, recorded)))
        .collect();
    let stands = released(None, NAMED_ROUTE, 231, &refused);
    assert_eq!(
        (
            stands.answer.clone(),
            stands.kept,
            stands.route_commands(),
            stands.ran(OWN_NUMBERS)
        ),
        (Ok(()), false, vec![], true),
        "the recorded route stands under the host's name: {:?}",
        stands.runs
    );
    let another = released(None, "10.9.0.0/16 via 10.0.1.1 proto a", 230, &[]);
    let append = route("append", NUMBERED_ROUTE);
    assert_eq!(
        (
            another.answer.clone(),
            another.kept,
            another.route_commands(),
            another.ran(OWN_NUMBERS)
        ),
        (Ok(()), false, vec![append.as_str()], true),
        "another route of the key stands under another name: {:?}",
        another.runs
    );
    let earlier = released(
        Some(&[PREFIX_ROUTE, NAMED_ROUTE]),
        NAMED_ROUTE,
        231,
        &refused,
    );
    assert_eq!(
        (
            earlier.answer.clone(),
            earlier.kept,
            earlier.route_commands(),
            earlier.ran(OWN_NUMBERS)
        ),
        (Ok(()), false, vec![], false),
        "a record in the host's name beside the listing that prints it: {:?}",
        earlier.runs
    );
}

/// A release asks the ENI's listing by numbers only where it can change a
/// verb: another device's route holds a recorded route's key, the ENI's
/// own listing does not hold the recorded words, and it holds a route to
/// the recorded destination with a value under a name of the host's
/// files, behind `proto`, `scope`, `tos`, `realm` or `realms`, whether a
/// strict read takes that line or not. A word there that a capture
/// writes for a value, a number in its form or a name `ip` holds built
/// in, is no host's name: the printed listing holds such a route in a
/// record's words, and the listing is not asked. Neither is it for a name
/// on a route to another destination, for the recorded words themselves,
/// or where no other route holds the key. A release that asked wherever
/// the recorded words are missing would start a program more on a host
/// that names no value.
#[test]
fn the_listing_by_numbers_is_asked_only_for_a_host_s_name_of_a_recorded_value() {
    let other = "10.9.0.0/16 via 10.0.1.1 dev ens7 \n";
    let rows: [(&str, &str, &str, bool); 14] = [
        (
            NUMBERED_ROUTE,
            "10.9.0.0/16 via 10.0.1.1 proto x dead linkdown",
            other,
            true,
        ),
        (NUMBERED_ROUTE, NAMED_ROUTE, other, true),
        (
            NUMBERED_ROUTE,
            "10.9.0.0/16 via 10.0.1.1 proto static",
            other,
            false,
        ),
        (
            NUMBERED_ROUTE,
            "10.9.0.0/16 via 10.0.1.1 proto 99",
            other,
            false,
        ),
        (
            NUMBERED_ROUTE,
            "10.8.0.0/16 via 10.0.1.1 proto x",
            other,
            false,
        ),
        (NUMBERED_ROUTE, NUMBERED_ROUTE, other, false),
        (NUMBERED_ROUTE, NAMED_ROUTE, "", false),
        (
            "10.9.0.0/16 via 10.0.1.1 scope 100",
            "10.9.0.0/16 via 10.0.1.1 scope lan",
            other,
            true,
        ),
        (
            "10.9.0.0/16 via 10.0.1.1 scope 100",
            "10.9.0.0/16 via 10.0.1.1 scope site",
            other,
            false,
        ),
        (
            "10.9.0.0/16 tos 0x28 via 10.0.1.1",
            "10.9.0.0/16 tos AF11 via 10.0.1.1",
            other,
            true,
        ),
        (
            "10.9.0.0/16 tos 0x28 via 10.0.1.1",
            "10.9.0.0/16 tos 0x10 via 10.0.1.1",
            other,
            false,
        ),
        (
            "10.9.0.0/16 via 10.0.1.1 realm 7",
            "10.9.0.0/16 via 10.0.1.1 realm cosmos",
            other,
            true,
        ),
        (
            "10.9.0.0/16 via 10.0.1.1 realms 5/6",
            "10.9.0.0/16 via 10.0.1.1 realms inner/outer",
            other,
            true,
        ),
        (
            "10.9.0.0/16 via 10.0.1.1 realms 5/6",
            "10.9.0.0/16 via 10.0.1.1 realms 5/7",
            other,
            false,
        ),
    ];
    for (recorded, own, complete, asked) in rows {
        let routes = format!("{own} \n{complete}{OTHER_LOCAL}");
        let host = read_beside(&routes, &first_links()).expect("the route read reads");
        assert_eq!(
            host.asks_numbers(&[recorded]),
            asked,
            "{recorded:?} beside {own:?} and {complete:?}"
        );
    }
}

/// The listing by numbers holds a recorded route where its line, read as
/// the ENI's own listing is read, is the recorded words once a protocol's
/// and a scope's number stand under the name `ip` holds built in: a
/// capture writes `proto static` for 4 and `scope link` for 253, and a
/// number for a value `ip` has no name for. Beside the other device's
/// route under the key, the recorded route then gets no command, and
/// `append` where the numbers name another route or the listing holds
/// none. A read that kept the numbers as printed would append the route
/// of the third row, which stands. A line an index leads is no route
/// command's, and fails the read.
#[test]
fn a_recorded_route_stands_on_the_eni_by_its_numbers_in_the_capture_s_spelling() {
    let other = "10.9.0.0/16 via 10.0.1.1 dev ens7 \n";
    let verb = |recorded: &str, own: &str, numbers: &str| {
        let routes = format!("{own} \n{other}{OTHER_LOCAL}");
        let mut host = read_beside(&routes, &first_links()).expect("the route read reads");
        host.number(numbers)
            .map(|()| verb_of(&host, recorded))
            .map_err(|error| error.kind())
    };
    let built_in = "10.9.0.0/16 via 10.0.1.1 proto static scope link realm 7";
    let named = "10.9.0.0/16 via 10.0.1.1 proto static scope link realm cosmos";
    assert_eq!(
        [
            verb(
                NUMBERED_ROUTE,
                NAMED_ROUTE,
                "10.9.0.0/16 via 10.0.1.1 proto 231 dead linkdown \n"
            ),
            verb(
                NUMBERED_ROUTE,
                NAMED_ROUTE,
                "10.9.0.0/16 via 10.0.1.1 proto 230 \n"
            ),
            verb(
                built_in,
                named,
                "10.9.0.0/16 via 10.0.1.1 proto 4 scope 253 realm 7 \n"
            ),
            verb(
                built_in,
                named,
                "10.9.0.0/16 via 10.0.1.1 proto 4 scope 254 realm 7 \n"
            ),
            verb(NUMBERED_ROUTE, NAMED_ROUTE, ""),
            verb(
                NUMBERED_ROUTE,
                NAMED_ROUTE,
                "0: 10.9.0.0/16 via 10.0.1.1 proto 231 \n"
            ),
        ],
        [
            Ok(None),
            Ok(Some("append")),
            Ok(None),
            Ok(Some("append")),
            Ok(Some("append")),
            Err(std::io::ErrorKind::InvalidData),
        ],
        "the verb of the recorded route beside the ENI's listing by numbers: the route, another \
         protocol, built-in names for two numbers, another scope, no route, a line an index leads"
    );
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
/// listing gives the device at its interface index, in the same route
/// read, whatever name the ENI had at its bind. Renamed `eth0`, its route
/// under that name is its own and the recorded route is replaced; a route
/// under the name the ENI had before, which another device has taken, is
/// that device's, and the recorded route is appended behind it. The name
/// is the object's `ifname`, whole: where the object names a lower
/// device, as a VLAN's does, that device stands in a member of its own,
/// so a route under the VLAN's name is the device's and a route under
/// another name is not.
#[test]
fn the_eni_s_routes_in_the_complete_listing_are_told_by_the_name_of_the_link_at_its_index() {
    let read = |links: &[Link], complete: &str| {
        let routes = format!("{complete}{OTHER_LOCAL}");
        read_beside(&routes, links)
            .map(|host| verb_of(&host, PREFIX_ROUTE))
            .map_err(|error| error.kind())
    };
    let mut renamed = links_naming(6, "eth0");
    "ens6".clone_into(&mut renamed[2].name);
    let under_eth0 = OWN_PREFIX.replace("dev ens6", "dev eth0");
    let vlan = first_with(Link::ether(6, "ens6.5", ENI_MAC).on("ens5"));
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
            Ok(Some("replace")),
            Ok(Some("append")),
        ],
        "(the ENI renamed eth0 beside a route under eth0 and beside one under the name another device \
         took, a device with a lower device beside a route under its name and beside one under \
         another)"
    );
}

/// The link listing gives a device's name in a member of its own, so a
/// name that holds `@` is taken whole. An ENI named `data@blue` holds a
/// route under `data@blue`, and the recorded route under its key is
/// replaced; a route under `data` is another device's, and the recorded
/// route is appended behind it. A release of an ENI under that name, in
/// both its link listings, replaces the recorded route and removes the
/// record.
#[test]
fn a_route_read_takes_the_eni_s_name_whole_where_it_holds_an_at_sign() {
    let at = links_naming(6, "data@blue");
    let read = |links: &[Link], route: &str| {
        let routes = format!("{route}{OTHER_LOCAL}");
        read_beside(&routes, links)
            .map(|host| verb_of(&host, GATEWAY_ROUTE))
            .map_err(|error| error.kind())
    };
    assert_eq!(
        [
            read(&at, "10.9.0.0/16 via 10.0.1.1 dev data@blue \n"),
            read(&at, "10.9.0.0/16 via 10.0.1.1 dev data \n"),
            read(&first_links(), "10.9.0.0/16 via 10.0.1.1 dev ens6 \n"),
        ],
        [Ok(Some("replace")), Ok(Some("append")), Ok(Some("replace"))],
        "(the name with an at sign beside a route under the whole name, beside one under the part \
         ahead of the sign, the plain name)"
    );
    let seen = released_listing(&at, &at, |outputs| {
        outputs.insert(
            OWN_ROUTES.into(),
            Some(format!("{PREFIX_ROUTE} \n{OWN_LOCAL}")),
        );
        let complete = OWN_PREFIX.replace("dev ens6", "dev data@blue");
        outputs.insert(HOST_ROUTES.into(), Some(format!("{complete}{OTHER_LOCAL}")));
    });
    assert_eq!(
        (seen.answer.clone(), seen.kept, seen.route_commands()),
        (Ok(()), false, vec![route("replace", PREFIX_ROUTE).as_str()]),
        "{:?}",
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

/// A link's alias is one string of its device's object in a link listing,
/// whatever it holds, and no line of a route listing: a release reads no
/// route and no witness of the tables out of the words behind a newline
/// in one. Here the second interface holds an alias, in both link
/// listings, whose second line reads as a local-table entry of the
/// loopback device, is blank, or is led by an index. Beside route listings
/// that hold the one route of the table a host names `all`, with no word
/// `table`, the release fails for its tables, at its `network` step behind
/// the addresses and ahead of every route command, with the record kept;
/// beside a route that lists its table it replaces the recorded route and
/// removes the record. Each ends as the control with no alias does.
#[test]
fn a_release_reads_no_route_and_no_table_witness_behind_an_alias_s_newline() {
    let entry = "x\nlocal 10.9.9.9 dev lo table local proto kernel scope host src 10.9.9.9";
    let released = |alias: Option<&str>, host: &str| {
        let mut links = first_links();
        if let Some(alias) = alias {
            links[2] = links[2].clone().alias(alias);
        }
        let seen = released_listing(&links, &links, |outputs| {
            outputs.insert(OWN_ROUTES.into(), Some(String::new()));
            outputs.insert(HOST_ROUTES.into(), Some(host.into()));
        });
        let tables = (seen.answer.as_ref()).is_err_and(|error| {
            error.contains("InvalidData")
                && error.contains("neither the device's own listing nor the complete listing")
        });
        (
            seen.failed_ahead_of_the_routes() && tables,
            seen.answer.is_ok() && !seen.kept,
            seen.route_commands().len(),
        )
    };
    let witnessed = format!("{NAMED_TABLE_ROUTE}{OTHER_LOCAL}");
    for alias in [Some(entry), Some("x\n"), Some("x\n8: y: table local"), None] {
        assert_eq!(
            [
                released(alias, NAMED_TABLE_ROUTE),
                released(alias, &witnessed)
            ],
            [(true, false, 0), (false, true, 1)],
            "the alias {alias:?}: (failed ahead of the routes for the tables, ended Ok with the record \
             removed, the route commands) beside the named table's route alone and beside a route that \
             lists its table"
        );
    }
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
    super::fake_routes4::list(&binder.kernel);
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
        super::fake_routes4::list(&binder.kernel);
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
        read_beside(complete, &first_links())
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
    let read = |links: &[Link], complete: &str| {
        let routes = format!("{complete}{OTHER_LOCAL}");
        let host = read_beside(&routes, links).expect("the route read reads");
        verb_of(&host, "10.9.0.0/16 via 10.0.1.1 metric 5")
    };
    let eni_named = links_naming(6, "nexthop");
    let other_named = links_naming(7, "nexthop");
    let plain = first_links();
    let read: Vec<_> = [
        (
            &eni_named,
            "10.9.0.0/16 via 10.0.1.1 dev nexthop metric 5 \n",
        ),
        (
            &plain,
            "10.9.0.0/16 via 10.0.1.1 dev ens6 proto nexthop metric 5 \n",
        ),
        (
            &plain,
            "10.9.0.0/16 dev ens6 scope nexthop metric 5 \n",
        ),
        (
            &plain,
            "10.9.0.0/16 metric 5 \\\tnexthop via 10.0.1.1 realm nexthop dev ens6 weight 1 \\\tnexthop via 10.0.1.2 dev ens6 weight 1 \n",
        ),
        (
            &other_named,
            "10.9.0.0/16 via 10.0.2.1 dev nexthop metric 5 \n",
        ),
        (
            &plain,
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

/// The ENI's name is the `ifname` of the object at its index, whole, and
/// it tells the ENI's routes only where no other object of the listing
/// carries it. Beside a second device named `ens6`, as a listing across a
/// rename can show, a route under `ens6` is told as another device's and
/// the recorded route is appended behind it; with no route under that name
/// the recorded route is replaced. A name that holds `@` is a name of its
/// own: beside a device named `ens6@red` or `ens60`, a route under `ens6`
/// is the ENI's and the recorded route is replaced.
#[test]
fn a_name_two_devices_of_the_link_listing_carry_tells_no_route_as_the_eni_s() {
    let read = |links: &[Link], complete: &str| {
        let routes = format!("{complete}{OTHER_LOCAL}");
        read_beside(&routes, links)
            .map(|host| verb_of(&host, PREFIX_ROUTE))
            .map_err(|error| error.kind())
    };
    let under = |name: &str| OTHER_PREFIX.replace("dev ens7", &format!("dev {name}"));
    assert_eq!(
        [
            read(&first_links(), &under("ens6")),
            read(&links_naming(7, "ens6"), &under("ens6")),
            read(&links_naming(7, "ens6"), ""),
            read(&links_naming(7, "ens6@red"), &under("ens6")),
            read(&links_naming(7, "ens60"), &under("ens6")),
        ],
        [
            Ok(Some("replace")),
            Ok(Some("append")),
            Ok(Some("replace")),
            Ok(Some("replace")),
            Ok(Some("replace")),
        ],
        "the ENI's name beside no other device of that name, beside one with a route under the name \
         and with none, and beside devices named ens6@red and ens60"
    );
}

/// The read names the ENI by `if<index>`, a word `ip` reads as a device's
/// name or altname ahead of an index. An object of another index that
/// holds the word, as its name or among its alternative names, fails the
/// read as `NotFound`: the listing by device may then be that device's.
/// The ENI's own object may hold it, and the words `altname if6` inside
/// another device's alias name no alternative name.
#[test]
fn a_route_read_whose_link_listing_shows_another_device_under_the_eni_s_word_is_refused() {
    let read = |links: &[Link]| {
        read_beside(OTHER_PREFIX, links)
            .map(drop)
            .map_err(|error| error.kind())
    };
    let second = |change: fn(Link) -> Link| {
        let mut links = first_links();
        links[2] = change(links[2].clone());
        links
    };
    let mut stacked = first_links();
    stacked[0] = Link::ether(5, "if6", "0a:00:00:00:00:01").on("ens7");
    assert_eq!(
        [
            read(&first_with(Link::ether(6, "ens6", ENI_MAC).altname("if6"))),
            read(&second(|link| link.altname("if6"))),
            read(&links_naming(7, "if6")),
            read(&stacked),
            read(&second(|link| link.alias("backup altname if6"))),
        ],
        [
            Ok(()),
            Err(std::io::ErrorKind::NotFound),
            Err(std::io::ErrorKind::NotFound),
            Err(std::io::ErrorKind::NotFound),
            Ok(()),
        ],
        "(the ENI's own alternative name, another device's alternative name, another device's name, \
         a device of that name stacked on another, the words inside another device's alias)"
    );
}

/// The kernel takes a backslash in an alternative name. A device whose
/// alternative name is `if6` and a backslash holds another word than
/// `if6`, as the first of its alternative names and as the last: the read
/// goes on beside that device. The controls, the plain name `if6` in each
/// place, fail the read as `NotFound`.
#[test]
fn an_altname_that_ends_in_a_backslash_of_its_own_is_not_the_word_without_it() {
    let read = |altnames: [&str; 2]| {
        let mut links = first_links();
        let plain = Link::ether(7, "ens7", "0a:77:77:77:77:77");
        links[2] = altnames.iter().fold(plain, |link, name| link.altname(name));
        read_beside(OTHER_PREFIX, &links)
            .map(drop)
            .map_err(|error| error.kind())
    };
    let held = Err(std::io::ErrorKind::NotFound);
    assert_eq!(
        [
            read(["if6\\", "enp0s7"]),
            read(["enp0s7", "if6\\"]),
            read(["if6", "enp0s7"]),
            read(["enp0s7", "if6"]),
        ],
        [Ok(()), Ok(()), held, held],
        "(the name with its own backslash as the first alternative name, the same as the last, the \
         plain name as the first, the plain name as the last)"
    );
}

/// A refusal of the read names the read, the ENI's interface index, what
/// it refused and the head of the refused line, 240 characters at most: a
/// multipath route's line can run to kilobytes.
#[test]
fn a_refusal_of_the_route_read_names_the_read_the_index_and_the_head_of_its_line() {
    let unreadable = format!("10.0.9.0/24 {}metric", "proto x ".repeat(100));
    let output = format!("{OTHER_PREFIX}{unreadable}\n");
    let error =
        (read_beside(&output, &first_links()).map(drop)).expect_err("a metric with no value");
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
/// listing, and the ENI's name from the object at its index in the link
/// listing behind them. A link listing with two objects at one index, the
/// ENI's or another, shows no one device there and fails the read as
/// `NotFound`. An alias is one string of its device's object: one that
/// spells a link line of the ENI's index is no second device, and the read
/// goes on. A line of the route listings that an index leads, as a link
/// line and an address line are, is no line a route command prints and
/// fails the read as `InvalidData`.
#[test]
fn a_route_read_beside_two_devices_at_one_index_or_a_line_no_route_command_printed_is_refused() {
    let read = |routes: &str, links: &[Link]| {
        read_beside(routes, links)
            .map(drop)
            .map_err(|error| error.kind())
    };
    let beside = |further: Link| {
        let mut links = first_links();
        links.push(further);
        links
    };
    let mut aliased = first_links();
    aliased[0] = aliased[0].clone().alias("x\n6: ens7: y");
    let led = [
        format!("{OTHER_PREFIX}6: ens6: <BROADCAST,MULTICAST,UP,LOWER_UP> mtu 9001\n"),
        format!("6: ens6    inet 10.0.1.5/24 scope global ens6\n{OTHER_PREFIX}"),
        format!("{OTHER_PREFIX}9: 10.0.9.0/24 metric 5\n"),
    ];
    let unreadable = Err(std::io::ErrorKind::InvalidData);
    let unnamed = Err(std::io::ErrorKind::NotFound);
    assert_eq!(
        [
            read(OTHER_PREFIX, &first_links()),
            read(
                OTHER_PREFIX,
                &beside(Link::ether(6, "ens8", "0a:88:88:88:88:88"))
            ),
            read(
                OTHER_PREFIX,
                &beside(Link::ether(5, "ens8", "0a:88:88:88:88:88"))
            ),
            read(OTHER_PREFIX, &aliased),
            read(&led[0], &first_links()),
            read(&led[1], &first_links()),
            read(&led[2], &first_links()),
        ],
        [
            Ok(()),
            unnamed,
            unnamed,
            Ok(()),
            unreadable,
            unreadable,
            unreadable
        ],
        "(the control, two devices at the ENI's index, two at another, an alias that spells a link \
         line of the ENI's index, a link line behind the routes, an address line ahead of them, a line \
         led by an index with a route's words)"
    );
}

/// The release's link listing shows `first` ahead of its first command
/// and `read` in its route read. The tuple reports, in order: a refusal of
/// the device at the index with the bind record intact and only listing
/// commands run, such a refusal ahead of the routes, `Ok` with the record
/// removed, and the
/// route command lines. The refusal is `NotFound` at the `network`
/// step for another MAC or another link type than the record's, and
/// `InvalidData` there for a listing whose device at the index has
/// no hardware address.
fn released_over_links(first: &[Link], read: &[Link]) -> (bool, bool, bool, Vec<String>) {
    let seen = released_listing(first, read, |outputs| {
        outputs.insert(
            OWN_ROUTES.into(),
            Some(format!("{PREFIX_ROUTE} \n{OWN_LOCAL}")),
        );
        outputs.insert(HOST_ROUTES.into(), Some(OTHER_LOCAL.into()));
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
/// the route read's listing does, it fails there behind the addresses
/// and ahead of every route command. The record stays in both. A rename
/// keeps the index and the address: the control lists the ENI under
/// another name in both listings, and the release replaces the recorded
/// route and removes the record.
#[test]
fn a_release_holds_the_link_at_its_index_to_the_recorded_mac() {
    let swapped = first_with(Link::ether(6, "ens6", "0a:99:99:99:99:99"));
    let renamed = first_with(Link::ether(6, "eth9", ENI_MAC));
    let replaced = vec![route("replace", PREFIX_ROUTE)];
    assert_eq!(
        [
            released_over_links(&swapped, &first_links()),
            released_over_links(&first_links(), &swapped),
            released_over_links(&first_links(), &first_links()),
            released_over_links(&renamed, &renamed),
        ],
        [
            (true, false, false, vec![]),
            (false, true, false, vec![]),
            (false, false, true, replaced.clone()),
            (false, false, true, replaced),
        ],
        "(failed before any command for the MAC, failed ahead of the routes for the MAC, ended Ok with \
         the record removed, the route commands) with another MAC at the index in the first listing, \
         in the route read's listing, in neither, and with the ENI renamed in both"
    );
}

/// An IP-in-IP tunnel, whose address is its local IPv4 address, and a TUN
/// device, which has no hardware address, each at the ENI's index. Each
/// alias reads `link/ether 0a:11:22:33:44:55`, the ENI's recorded MAC.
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
/// index and the recorded MAC as its address, the members `link_type` and
/// `address` of its object, in each of the release's two link listings.
#[test]
fn a_link_of_another_type_at_the_index_fails_a_release_whatever_its_alias_holds() {
    let [first_tunnel, first_tun] = other_types().map(first_with);
    assert_eq!(
        [
            released_over_links(&first_tunnel, &first_links()),
            released_over_links(&first_tun, &first_links()),
            released_over_links(&first_links(), &first_tunnel),
            released_over_links(&first_links(), &first_tun),
        ],
        [
            (true, false, false, vec![]),
            (true, false, false, vec![]),
            (false, true, false, vec![]),
            (false, true, false, vec![]),
        ],
        "(failed for the MAC with the record intact and only listings run, failed for the MAC ahead of \
         the routes, ended Ok with the record removed, the route commands) with the tunnel in the first \
         listing, the TUN device there, and each of the two in the route read's listing"
    );
}

/// The MAC check reads the ENI's link type and address and
/// passes over the alias text. With the alias
/// `link/ether 0a:99:99:99:99:99` on the ENI in both listings,
/// the release replaces the recorded route and removes the record.
#[test]
fn an_ethernet_link_at_the_index_passes_a_release_whatever_its_alias_holds() {
    let aliased = first_with(Link::ether(6, "ens6", ENI_MAC).alias("link/ether 0a:99:99:99:99:99"));
    assert_eq!(
        released_over_links(&aliased, &aliased),
        (false, false, true, vec![route("replace", PREFIX_ROUTE)]),
        "(failed for the MAC with the record intact and only listings run, failed for the MAC ahead of \
         the routes, ended Ok with the record removed, the route commands)"
    );
}

/// A listing holds a device group's name as a member of its own: a group
/// named as a link type names none, in either listing of a release.
#[test]
fn an_ethernet_link_at_the_index_passes_a_release_whatever_its_group_is_named() {
    let grouped = first_with(Link {
        group: "link/uplink".to_owned(),
        ..Link::ether(6, "ens6", ENI_MAC)
    });
    let replaced = vec![route("replace", PREFIX_ROUTE)];
    assert_eq!(
        [
            released_over_links(&grouped, &first_links()),
            released_over_links(&first_links(), &grouped),
        ],
        [
            (false, false, true, replaced.clone()),
            (false, false, true, replaced),
        ],
        "(failed for the MAC with the record intact and only listings run, failed for the MAC ahead of \
         the routes, ended Ok with the record removed, the route commands) with the ENI in the group \
         link/uplink in the first listing, and in the route read's listing"
    );
}

/// A record with no route runs no route command, and its release still
/// makes the route read with its link listing: where that listing shows an
/// IP-in-IP tunnel at the index, the release fails at its `network` step behind
/// the address, with the record kept.
#[test]
fn a_release_whose_record_holds_no_route_fails_the_mac_check_of_its_route_read() {
    let address = "ip addr replace 10.0.1.5/24 brd 10.0.1.255 metric 1003 dev if6";
    let released = |read: Vec<Link>| {
        let (fixture, metadata) = with_secondary();
        let binder = new_binder(&fixture);
        (binder.kernel.outputs.borrow_mut()).insert(CAPTURED_ROUTES.into(), Some(OWN_LOCAL.into()));
        super::fake_routes4::list(&binder.kernel);
        let bound = bind_eni(&binder, None, &metadata).expect("premise: the bind succeeds");
        let record = mappings_path(&fixture.state_dir());
        let written = std::fs::read(&record).expect("premise: the bind wrote its record");
        let first = [Some(fake_links::json(&first_links()))].into();
        (binder.kernel.queued.borrow_mut()).insert(LINKS.into(), first);
        let mut outputs = binder.kernel.outputs.borrow_mut();
        outputs.insert(OWN_ROUTES.into(), Some(OWN_LOCAL.into()));
        outputs.insert(HOST_ROUTES.into(), Some(OTHER_LOCAL.into()));
        outputs.insert(LINKS.into(), Some(fake_links::json(&read)));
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
    let [tunnel, _] = other_types();
    assert_eq!(
        [released(first_links()), released(first_with(tunnel))],
        [
            (Some(vec![]), false, true, None, true, 0),
            (Some(vec![]), true, false, Some(true), true, 0),
        ],
        "(the recorded routes, failed for the MAC at the network step, ended Ok, the \
         record's bytes are the bind's or the record is gone, the address replayed, the route commands) \
         with the ENI's own object and with the tunnel in the route read's listing"
    );
}

/// A release judges the link listing of its route read by itself, whatever
/// the listing ahead of its first command showed. A route under the name
/// the second listing gives the device at the index is the ENI's, though
/// the first listing showed the ENI under another name: the recorded route
/// is replaced. Where the second listing shows two devices under the ENI's
/// name, a route under that name is told as another device's, and the
/// recorded route is appended behind it. A second listing in which another
/// device holds the word `if6`, one that shows two devices at one index,
/// and one outside the closed form, fail the
/// release at its `network` step behind the addresses and ahead of every
/// route command, as `NotFound`, `NotFound` and `InvalidData`.
#[test]
fn a_release_judges_the_link_listing_of_its_route_read_by_itself() {
    let released = |first: &[Link], read: &[Link], own: &str, complete: String| {
        let seen = released_listing(first, read, |outputs| {
            outputs.insert(OWN_ROUTES.into(), Some(own.into()));
            outputs.insert(HOST_ROUTES.into(), Some(complete));
        });
        (
            seen.answer.clone(),
            seen.kept,
            seen.route_commands().join("; "),
        )
    };
    let own = format!("{PREFIX_ROUTE} \n{OWN_LOCAL}");
    assert_eq!(
        [
            released(
                &links_naming(6, "old"),
                &first_links(),
                &own,
                format!("{OWN_PREFIX}{OTHER_LOCAL}"),
            ),
            released(
                &first_links(),
                &links_naming(7, "ens6"),
                OWN_LOCAL,
                OTHER_PREFIX.replace("dev ens7", "dev ens6"),
            ),
        ],
        [
            (Ok(()), false, route("replace", PREFIX_ROUTE)),
            (Ok(()), false, route("append", PREFIX_ROUTE)),
        ],
        "(the answer, the record kept, the route commands) with the ENI under another name in the \
         first listing than in the second, and with two devices under its name in the second"
    );
    let refused = |read: String, kind: &str| {
        let seen = released_through("", |kernel| {
            let first = [Some(fake_links::json(&first_links()))].into();
            kernel.queued.borrow_mut().insert(LINKS.into(), first);
            (kernel.outputs.borrow_mut()).insert(LINKS.into(), Some(read));
        });
        seen.failed_ahead_of_the_routes()
            && (seen.answer.as_ref()).is_err_and(|error| error.contains(kind))
    };
    let spaced = fake_links::json(&first_links()).replace("}]\n", "} ]\n");
    assert!(
        spaced.ends_with("} ]\n"),
        "premise: a space stands ahead of the array's close: {spaced:?}"
    );
    let mut doubled = first_links();
    doubled.push(Link::ether(6, "ens8", "0a:88:88:88:88:88"));
    assert_eq!(
        [
            refused(fake_links::json(&links_naming(7, "if6")), "NotFound"),
            refused(fake_links::json(&doubled), "NotFound"),
            refused(spaced, "InvalidData"),
        ],
        [true, true, true],
        "(another device named if6 in the second listing, two devices at the ENI's index there, a \
         second listing with a space ahead of its array's close) fail the release ahead of every \
         route command"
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
/// another device: a capture reads the tool's JSON of the routes, which
/// the case leaves as the fixture's host prints it, and the rollback's
/// route read the printed listings the case scripts. The rollback returns the ENI to `ena`, runs no replace
/// of the recorded route, which the kernel would refuse, and removes the
/// record; the bind answers its failed driver step.
#[test]
fn a_failed_bind_s_rollback_restores_beside_another_device_s_route() {
    let replace = route("replace", PREFIX_ROUTE);
    let (fixture, metadata) = with_secondary();
    let binder = new_binder(&fixture);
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
        runs.iter().any(|run| run == super::fake_routes4::ROUTES4),
        "premise: the bind's captures read the tool's JSON of the routes: {runs:?}"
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
