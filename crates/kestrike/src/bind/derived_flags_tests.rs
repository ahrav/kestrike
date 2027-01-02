//! ENI-only binds whose kernel-derived state differs between the two checks.
//!
//! The state is the lease lifetimes, the `dynamic` and `secondary` address
//! flags, the `linkdown` and `dead` route flags and the carrier flag. The
//! capture leaves all of them out of the network state, so each bind goes
//! through and its record holds none of them. The controls change the
//! configuration itself, which the second check refuses.
//!
//! Each test decides its verdict into an `Outcome`, lets the fixture and the
//! binder go, and asserts after that.

use std::fs;

use super::binder::{BindError, mappings_path};
use super::binder_tests::{between_checks, bind_eni, new_binder, observed, untouched};
use super::eni::NetState;
use super::fake_links::{self, Address, FOREVER};
use super::fake_routes4;
use super::fixture::{ENI_BDF, ENS6_LOCAL, FakeKernel, FakeMetadata, Fixture};
use super::mappings::Mappings;

// The two command lines the fake kernel answers for the ENI's addresses and
// routes.
const SHOW_ADDR: &str = "ip -json -details -N addr show dev ens6";
const SHOW_ROUTE: &str = "ip -4 -o route show table all dev ens6";

// The route listing every bind's first check reads: the address's prefix
// route, two routes through the gateway, and the local table's entries of
// the device's local and broadcast addresses.
const ROUTES: &str = "10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003\n\
    10.9.0.0/16 via 10.0.1.1\n\
    10.8.0.0/16 via 10.0.1.1\n\
    local 10.0.1.5 table local proto kernel scope host src 10.0.1.5\n\
    broadcast 10.0.1.255 table local proto kernel scope link src 10.0.1.5\n";

// What a record holds of the listings above and of `address_lines`: no
// lifetime, no address flag, no route flag, no local-table entry.
const RECORDED_ADDRESSES: [&str; 2] = ["10.0.1.5/24 brd 10.0.1.255 metric 1003", "10.0.1.6/24"];
const RECORDED_ROUTES: [&str; 3] = [
    "10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003",
    "10.9.0.0/16 via 10.0.1.1",
    "10.8.0.0/16 via 10.0.1.1",
];

const ON_VFIO: (Option<&str>, Option<&str>) = (Some("vfio-pci"), Some("vfio-pci"));
const ON_ENA: (Option<&str>, Option<&str>) = (Some("ena"), None);

fn addresses(first: (&[&str], u32), second: (&[&str], u32)) -> [Address; 2] {
    let with = |address: Address, (flags, lifetime): (&[&str], u32)| {
        (flags.iter())
            .fold(address, |address, flag| address.flag(flag))
            .lifetimes(lifetime, lifetime)
    };
    let leased = Address::inet("10.0.1.5", 24, "ens6")
        .metric(1003)
        .broadcast("10.0.1.255");
    [
        with(leased, first),
        with(Address::inet("10.0.1.6", 24, "ens6"), second),
    ]
}

fn listed(addresses: &[Address]) -> String {
    fake_links::addressed(&fake_links::ens6(), addresses)
}

// What one bind left behind, read before the fixture goes.
#[derive(Debug, PartialEq, Eq)]
struct Outcome {
    // The network state of the returned record, or the refusal's text.
    bound: Result<NetState, String>,
    refused_changed: bool,
    // The network state of the record file, when one exists and reads.
    recorded: Option<NetState>,
    record_exists: bool,
    // The ENI's driver and driver override after the bind.
    driver: (Option<String>, Option<String>),
    no_driver_write: bool,
}

impl Outcome {
    fn driver(&self) -> (Option<&str>, Option<&str>) {
        (self.driver.0.as_deref(), self.driver.1.as_deref())
    }
}

// Binds the ENI alone over a fresh fixture that `prepare` set up.
fn bind_after(prepare: impl FnOnce(&Fixture, &super::binder::Binder<FakeKernel>)) -> Outcome {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    prepare(&fixture, &binder);
    let bound = bind_eni(&binder, None, &FakeMetadata::new());
    let refused_changed = matches!(bound, Err(BindError::Changed));
    let net = |mappings: Mappings| mappings.eni.map(|binding| binding.net);
    let path = mappings_path(&fixture.state_dir());
    Outcome {
        bound: match bound {
            Ok(mappings) => net(mappings).ok_or_else(|| "a record without the ENI".to_owned()),
            Err(refusal) => Err(format!("{refusal:?}")),
        },
        refused_changed,
        recorded: Mappings::read(&path).ok().and_then(net),
        record_exists: path.exists(),
        driver: observed(&fixture, ENI_BDF),
        no_driver_write: untouched(&binder),
    }
}

// Binds the ENI alone while the fake kernel answers the first check with the
// first address and route listings and the second check with the second.
fn bind_seeing(addresses: [String; 2], routes: [&str; 2]) -> Outcome {
    bind_after(|_, binder| {
        let mut queued = binder.kernel.queued.borrow_mut();
        queued.insert(SHOW_ADDR.into(), addresses.map(Some).into());
        queued.insert(
            SHOW_ROUTE.into(),
            routes.map(|listing| Some(listing.to_owned())).into(),
        );
        drop(queued);
        // The tool prints the same routes as JSON for each of the bind's two captures.
        fake_routes4::queue(&binder.kernel, "ens6", &routes, ENS6_LOCAL);
    })
}

// Binds the ENI alone while the device's sysfs `flags` hold `before` at the
// first check and `after` at the second.
fn bind_with_flags(before: &'static str, after: &'static str) -> Outcome {
    bind_after(|fixture, binder| {
        fixture.file("sys/class/net/ens6/flags", before);
        let flags = fixture.host.sys.join("class/net/ens6/flags");
        between_checks(fixture, binder, move || fs::write(flags, after).unwrap());
    })
}

fn assert_bound(case: &str, outcome: &Outcome, addresses: &[&str], routes: &[&str]) {
    let net = match &outcome.bound {
        Ok(net) => net,
        Err(refusal) => panic!("{case}: the bind refused: {refusal}"),
    };
    assert_eq!(net.addresses, addresses, "{case}: recorded addresses");
    assert_eq!(net.routes, routes, "{case}: recorded routes");
    assert!(net.up, "{case}: the link is recorded up");
    assert_eq!(net.mtu.get(), 9001, "{case}: recorded MTU");
    assert_eq!(
        outcome.recorded.as_ref(),
        Some(net),
        "{case}: the record file holds the returned network state"
    );
    assert_eq!(outcome.driver(), ON_VFIO, "{case}: the ENI's driver");
    assert!(!outcome.no_driver_write, "{case}: the bind moved the ENI");
}

fn assert_refused_changed(case: &str, outcome: &Outcome) {
    assert!(outcome.refused_changed, "{case}: {:?}", outcome.bound);
    assert!(outcome.no_driver_write, "{case}: a driver write");
    assert!(!outcome.record_exists, "{case}: a mappings file");
    assert_eq!(outcome.driver(), ON_ENA, "{case}: the ENI's driver");
}

// Between the checks both leases count down, the first address loses
// `dynamic` with its lease made permanent, the second gains `dynamic` and
// `secondary`, one route gains `linkdown` and another `dead`. None of these
// is captured, so the second check sees the same configuration: the bind
// moves the ENI to `vfio-pci` and records addresses and routes without
// lifetimes and without those flags.
#[test]
fn lifetimes_and_derived_flags_changing_between_the_checks_still_bind() {
    let first = listed(&addresses((&["dynamic"], 3000), (&[], FOREVER)));
    let second = listed(&addresses(
        (&[], FOREVER),
        (&["secondary", "dynamic"], 2990),
    ));
    let marked = ROUTES
        .replace(
            "10.9.0.0/16 via 10.0.1.1",
            "10.9.0.0/16 via 10.0.1.1 linkdown",
        )
        .replace("10.8.0.0/16 via 10.0.1.1", "10.8.0.0/16 via 10.0.1.1 dead");
    let outcome = bind_seeing([first, second], [ROUTES, &marked]);
    assert_bound(
        "flags appearing",
        &outcome,
        &RECORDED_ADDRESSES,
        &RECORDED_ROUTES,
    );
}

// The same differences in the other direction: the flags and the leases the
// first check read are gone at the second. The record is the same one.
#[test]
fn lifetimes_and_derived_flags_going_between_the_checks_still_bind() {
    let first = listed(&addresses(
        (&["dynamic"], 3000),
        (&["secondary", "dynamic"], 600),
    ));
    let second = listed(&addresses((&[], FOREVER), (&[], FOREVER)));
    let marked = ROUTES
        .replace("10.9.0.0/16 via 10.0.1.1", "10.9.0.0/16 via 10.0.1.1 dead")
        .replace(
            "10.8.0.0/16 via 10.0.1.1",
            "10.8.0.0/16 via 10.0.1.1 linkdown",
        );
    let outcome = bind_seeing([first, second], [&marked, ROUTES]);
    assert_bound(
        "flags going",
        &outcome,
        &RECORDED_ADDRESSES,
        &RECORDED_ROUTES,
    );
}

// Routes the kernel marks `linkdown` and `dead` at both checks, under
// addresses that carry `dynamic`, `secondary` and a lease at both: the
// record holds the routes and the addresses without the flags and the
// lifetimes, so release replays neither a state flag nor a lease.
#[test]
fn flags_present_at_both_checks_are_not_recorded() {
    let addresses = listed(&addresses(
        (&["dynamic"], 3000),
        (&["secondary", "dynamic"], 600),
    ));
    let marked = ROUTES
        .replace(
            "10.9.0.0/16 via 10.0.1.1",
            "10.9.0.0/16 via 10.0.1.1 linkdown",
        )
        .replace(
            "10.8.0.0/16 via 10.0.1.1",
            "10.8.0.0/16 via 10.0.1.1 dead linkdown",
        );
    let outcome = bind_seeing([addresses.clone(), addresses], [&marked, &marked]);
    assert_bound(
        "flags at both checks",
        &outcome,
        &RECORDED_ADDRESSES,
        &RECORDED_ROUTES,
    );
}

// `IFF_RUNNING` (0x40) follows the carrier while `IFF_UP` (0x1) stays set.
// The capture reads the administrative state alone, so a carrier that goes
// or comes between the checks still binds, and the record holds the link up
// with the fixture's one address and one route.
#[test]
fn a_carrier_flag_changing_between_the_checks_still_binds() {
    let lost = bind_with_flags("0x1043\n", "0x1003\n");
    let gained = bind_with_flags("0x1003\n", "0x1043\n");
    let address = &RECORDED_ADDRESSES[..1];
    let route = &RECORDED_ROUTES[..1];
    assert_bound("the carrier lost", &lost, address, route);
    assert_bound("the carrier gained", &gained, address, route);
}

// The controls: the same binds, with a second check that reads a changed
// configuration. Another prefix on an address, a removed address, a removed
// route and the link set administratively down each refuse `Changed` with
// no driver write and no mappings file, and the ENI stays on `ena`.
#[test]
fn a_changed_configuration_between_the_checks_refuses_changed() {
    let both = addresses((&["dynamic"], 3000), (&[], FOREVER));
    let addresses = listed(&both);
    let one_address = listed(&both[..1]);
    let mut narrower = both.clone();
    narrower[1].prefix = 25;
    let other_prefix = listed(&narrower);
    let one_route_less = ROUTES.replace("10.8.0.0/16 via 10.0.1.1\n", "");
    let outcomes = [
        (
            "the premise: an unchanged second read binds",
            bind_seeing([addresses.clone(), addresses.clone()], [ROUTES, ROUTES]),
        ),
        (
            "a changed address",
            bind_seeing([addresses.clone(), other_prefix], [ROUTES, ROUTES]),
        ),
        (
            "a removed address",
            bind_seeing([addresses.clone(), one_address], [ROUTES, ROUTES]),
        ),
        (
            "a removed route",
            bind_seeing([addresses.clone(), addresses], [ROUTES, &one_route_less]),
        ),
        ("the link set down", bind_with_flags("0x1043\n", "0x1042\n")),
    ];
    let [(premise, unchanged), refused @ ..] = &outcomes;
    assert_bound(premise, unchanged, &RECORDED_ADDRESSES, &RECORDED_ROUTES);
    for (case, outcome) in refused {
        assert_refused_changed(case, outcome);
    }
}
