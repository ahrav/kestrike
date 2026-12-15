//! A release of the ENI while another device holds a route under the key
//! of one of the ENI's recorded routes: the destination, type of service
//! and metric of a main-table route.
//!
//! The kernel appends an address's prefix route behind a route of another
//! device under the same key, so a second interface in the ENI's subnet
//! whose address has the metric of the ENI's holds the first route of that
//! key once the ENI's address returns. An IPv4 `route replace` whose exact
//! match stands behind another route of its key answers `EEXIST`, and one
//! with no exact match writes over the first route of the key.
//!
//! Each case binds the fixture's ENI alone over the fake kernel and then
//! plants the host's routes as `ip` lists them at the release, since a
//! capture refuses a host route under the key of a route of the ENI. The
//! fake kernel refuses each command the case names, as the kernel refuses
//! it in that state.

use super::binder::mappings_path;
use super::binder_tests::{bind_eni, new_binder, observed, with_secondary};
use super::fixture::ENI_BDF;

/// The route the fixture's bind records: the prefix route of the ENI's one
/// address, as `ip` lists it by device.
const PREFIX_ROUTE: &str = "10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003";
/// The ENI's own routes, listed by its interface index.
const OWN_ROUTES: &str = "ip -4 -o route show table all dev if6";
/// Every IPv4 route of the host.
const HOST_ROUTES: &str = "ip -4 -o route show table all";
/// The local-table entries the kernel derives from the ENI's address, as
/// the listing by device prints them.
const OWN_LOCAL: &str = "local 10.0.1.5 table local proto kernel scope host src 10.0.1.5 \n\
                         broadcast 10.0.1.255 table local proto kernel scope link src 10.0.1.5 \n";

/// What one release showed: its answer, whether the record stayed, the
/// ENI's driver behind it and every command line the fake kernel ran.
struct Released {
    answer: Result<(), String>,
    kept: bool,
    driver: Option<String>,
    runs: Vec<String>,
}

impl Released {
    /// Whether the release ran the command line `command`.
    fn ran(&self, command: &str) -> bool {
        self.runs.iter().any(|run| run == command)
    }
}

/// The command line of the `ip route` command of `verb` that names `route`
/// on the ENI's index.
fn route(verb: &str, route: &str) -> String {
    format!("ip route {verb} {route} dev if6")
}

/// Binds the fixture's ENI beside a second interface of its subnet, then
/// releases it on a host whose listing by the ENI's index prints `own` and
/// whose complete listing prints `host`, with each command line of
/// `refused` failing as its run.
fn released_beside(own: &str, host: &str, refused: &[String]) -> Released {
    let (fixture, metadata) = with_secondary();
    let binder = new_binder(&fixture);
    bind_eni(&binder, None, &metadata).expect("premise: the bind succeeds");
    let mut outputs = binder.kernel.outputs.borrow_mut();
    outputs.insert(OWN_ROUTES.into(), Some(own.into()));
    outputs.insert(HOST_ROUTES.into(), Some(host.into()));
    for command in refused {
        outputs.insert(command.clone(), None);
    }
    drop(outputs);
    binder.kernel.runs.borrow_mut().clear();
    let answer = binder.release(&[]).map_err(|error| format!("{error:?}"));
    let runs = binder.kernel.runs.borrow().clone();
    Released {
        answer,
        kept: mappings_path(&fixture.state_dir()).exists(),
        driver: observed(&fixture, ENI_BDF).0,
        runs,
    }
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
