//! The ENI's restoration domain at the bind's two captures and at release:
//! every unrepresented attribute refuses before any ENI driver write, a
//! record releases as it stands, and real network namespaces round-trip a
//! supported configuration through the production capture and restore
//! batch.
//!
//! The scripted cases run on the fake kernel over an IPv6 address table
//! holding the device's link-local address, with the fixture's tree on a
//! tmpfs where the host has one ([`scripted_fixture`]). Each plants one attribute,
//! through the full output of one or two `ip` commands or one more line of
//! that table, at the first capture or between the captures of a combined
//! bind, and judges the driver write log, the fixture's drivers and the
//! record path.
//!
//! The namespace cases run each in a fresh child of the test executable
//! under `unshare --user --map-root-user --net --mount`, with its own
//! sysfs mounted and a file system of its own at `/run`, where a replay's
//! route-step lock lies, over dummy and veth interfaces. A case captures
//! the ENI's
//! state with [`Host::net_state`] and the system kernel, recreates the
//! device as a driver rebind does, with the same MAC, default state and
//! possibly another name, replays the record with
//! [`Binder::restore_net_at`] at the interface index the namespace's sysfs
//! gives the recreated device, and compares independent `ip -j` snapshots of
//! the namespace's links, addresses and routes taken before the capture and
//! after the replay. The
//! comparison applies the normalization `normalize` lists to the ENI's
//! entries alone, renewing lifetimes in the snapshot before the capture
//! only; every other interface's entries compare raw.
//! The case of several addresses and routes on an up link then makes a
//! second round trip in its namespace, beside a second dummy that holds
//! routes under the keys of two of the ENI's recorded routes
//! ([`round_trip_beside_same_key_routes`]): the other device gains them
//! behind the rebind, as a returned device meets them, and a snapshot of
//! its own behind that gain holds what the replay must leave unchanged.
//! The case of the proxy lookup captures and replays nothing: it holds the
//! lookup of a bind's neighbor read ([`without_proxy`]) to proxy entries
//! its namespace's kernel holds.
//! Namespace evidence covers the capture, the replay and that lookup; PCI
//! and VFIO hardware lie outside it.
//!
//! This module's inventory [`REQUIRED`] is frozen here. Every case has a
//! stable name, a lane and a deadline declared before it runs; a case past
//! its deadline is missing evidence and fails. The QEMU guest binder runs
//! the scheduled exact IDs after its release checks, and reports each
//! completed namespace child separately from its own libtest result.

use std::cell::Cell;
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::net::Ipv4Addr;
use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::binder::{BindError, BindRequest, Binder, EniRequest, mappings_path};
use super::binder_tests::{
    ALLOWLISTED, PEERS, bind_eni, neighbors_untouched, new_binder, observed, untouched,
};
use super::eni::{Eni, EniError, NetState, without_proxy};
use super::fake_links::{self, Address};
use super::fake_routes::READ6;
use super::fixture::{
    BDF, ENI, ENI_BDF, FakeKernel, FakeMetadata, Fixture, ROUTE_READ, VOLUME, executable_beside,
    output_quiet, status_quiet, temp_base, tmpfs_or_temp_dir,
};
use super::host::{Census, Fed, Host, Kernel, Started, SysfsKernel};
use super::kind::DeviceRequest;
use super::mappings::{EniBinding, Mappings};
use crate::exact_child::{self, ExactChild};

/// One declared case: its stable name, deadline and run, which panics when
/// a check fails. The run's kind selects the case's lane: a
/// [`Run::Namespace`] case runs in a real user and network namespace by
/// exact ID among the ignored cases, and every other kind runs in the
/// ordinary workspace lane on the fake kernel.
struct Case {
    name: &'static str,
    deadline: Duration,
    run: Run,
}

#[derive(Clone, Copy)]
enum Run {
    /// The attribute planted before the first capture.
    First(&'static Attribute),
    /// The attribute planted between the two captures of a combined bind.
    Between(&'static Attribute),
    Scripted(fn()),
    /// The exact test ID of the namespace case's own test.
    Namespace(&'static str),
}

/// A scripted case finishes within 100 ms in an unoptimized build on a
/// development host; ten seconds leaves a hundredfold margin.
const SCRIPTED: Duration = Duration::from_secs(10);
/// [`Fixture::new`] with its tree under [`tmpfs_or_temp_dir`], so the case's
/// file steps wait on no disk that other work on the host writes to where
/// `/dev/shm` is a writable tmpfs.
fn scripted_fixture() -> Fixture {
    Fixture::under(&tmpfs_or_temp_dir(), 4096)
}
/// A namespace case, its child's start included, finishes within one
/// second on a development host; thirty seconds leaves room for a loaded
/// runner or guest.
const NAMESPACE: Duration = Duration::from_secs(30);

fn every_namespace() -> Duration {
    CASES
        .iter()
        .filter(|case| matches!(case.run, Run::Namespace(_)))
        .map(|case| case.deadline + exact_child::DRAINS)
        .sum::<Duration>()
        + NAMESPACE
}

/// One approved unrepresented attribute: the fake kernel's full output of
/// each command it plants, the IPv6 address table line it plants beside
/// the device's link-local address, which every case's table holds, and
/// the detail its refusal names.
pub(super) struct Attribute {
    pub(super) name: &'static str,
    pub(super) outputs: &'static [(&'static str, &'static str)],
    pub(super) inet6: Option<&'static str>,
    pub(super) device: Option<fn() -> String>,
    pub(super) detail: &'static str,
}

impl Attribute {
    pub(super) fn planted(&self) -> Vec<(String, String)> {
        let texts = (self.outputs.iter())
            .map(|(command, output)| ((*command).to_owned(), (*output).to_owned()));
        let device = (self.device).map(|device| (fake_links::address_listing("ens6"), device()));
        texts.chain(device).collect()
    }
}

fn leased() -> Address {
    Address::inet("10.0.1.5", 24, "ens6")
        .metric(1003)
        .broadcast("10.0.1.255")
}

fn listed(link: &fake_links::Link, address: Address) -> String {
    fake_links::addressed(link, &[address])
}

const SHOW_ROUTE: &str = "ip -4 -o route show table all dev ens6";
const SHOW_RULE: &str = "ip -4 -o rule show";
const SHOW_ROUTE6: &str = READ6[1];
const SHOW_RULE6: &str = READ6[2];
const MAIN_ROUTE: &str = "10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003\n";
const DEFAULT_RULES: &str =
    "0:\tfrom all lookup local\n32766:\tfrom all lookup main\n32767:\tfrom all lookup default\n";
pub(super) const LINK_LOCAL: &str = "fe800000000000000000000000000005 03 40 20 80     ens6\n";

pub(super) const ATTRIBUTES: [Attribute; 13] = [
    Attribute {
        name: "scope",
        outputs: &[],
        inet6: None,
        device: Some(|| listed(&fake_links::ens6(), leased().scope("253"))),
        detail: "scope",
    },
    Attribute {
        name: "label",
        outputs: &[],
        inet6: None,
        device: Some(|| listed(&fake_links::ens6(), leased().label("ens6:x"))),
        detail: "label",
    },
    Attribute {
        name: "peer",
        outputs: &[],
        inet6: None,
        device: Some(|| {
            let peered = Address::inet("10.0.1.5", 32, "ens6").peer("10.0.1.6");
            listed(&fake_links::ens6(), peered)
        }),
        detail: "peer",
    },
    Attribute {
        name: "deprecated",
        outputs: &[],
        inet6: None,
        device: Some(|| {
            let deprecated = leased()
                .flag("deprecated")
                .flag("dynamic")
                .lifetimes(3000, 0);
            listed(&fake_links::ens6(), deprecated)
        }),
        detail: "deprecated",
    },
    Attribute {
        name: "unrecognized-word",
        outputs: &[],
        inet6: None,
        device: Some(|| listed(&fake_links::ens6(), leased().flag("tentative"))),
        detail: "addresses",
    },
    Attribute {
        name: "other-table",
        outputs: &[(
            SHOW_ROUTE,
            "10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003\n10.8.0.0/16 via 10.0.1.1 table 7\n",
        )],
        inet6: None,
        device: None,
        detail: "routes",
    },
    Attribute {
        name: "local-table-spoof",
        outputs: &[(
            SHOW_ROUTE,
            "10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003\nlocal 10.0.1.9 table local proto kernel scope host src 10.0.1.5\n",
        )],
        inet6: None,
        device: None,
        detail: "routes",
    },
    Attribute {
        name: "rule-address",
        outputs: &[(
            SHOW_RULE,
            "0:\tfrom all lookup local\n32765:\tfrom 10.0.1.5 lookup 7\n32766:\tfrom all lookup main\n",
        )],
        inet6: None,
        device: None,
        detail: "rules",
    },
    Attribute {
        name: "rule-device",
        outputs: &[(
            SHOW_RULE,
            "0:\tfrom all lookup local\n32765:\tfrom all iif ens6 lookup 7\n32766:\tfrom all lookup main\n",
        )],
        inet6: None,
        device: None,
        detail: "rules",
    },
    Attribute {
        name: "rule-altname",
        outputs: &[(
            SHOW_RULE,
            "0:\tfrom all lookup local\n32765:\tfrom all oif enp0s6 lookup 7\n32766:\tfrom all lookup main\n",
        )],
        inet6: None,
        device: Some(|| {
            listed(
                &fake_links::ens6().altname("enp0s6"),
                fake_links::ens6_address(),
            )
        }),
        detail: "rules",
    },
    Attribute {
        name: "ipv6-beyond-link-local",
        outputs: &[],
        inet6: Some("fec00000000000000000000000000005 03 40 40 80     ens6\n"),
        device: None,
        detail: "ipv6",
    },
    Attribute {
        name: "ipv6-other-table",
        outputs: &[(
            SHOW_ROUTE6,
            "[{\"type\":\"1\",\"dst\":\"fe80::/64\",\"dev\":\"ens6\",\"table\":\"254\",\"protocol\":\"2\",\"scope\":\"0\",\"metric\":256,\"flags\":[],\"pref\":\"medium\"},\
             {\"type\":\"1\",\"dst\":\"2001:db8::/64\",\"dev\":\"ens6\",\"table\":\"7\",\"protocol\":\"3\",\"scope\":\"0\",\"metric\":1024,\"flags\":[],\"pref\":\"medium\"}]\n",
        )],
        inet6: None,
        device: None,
        detail: "routes",
    },
    Attribute {
        name: "ipv6-rule-device",
        outputs: &[(
            SHOW_RULE6,
            "[{\"priority\":0,\"src\":\"all\",\"table\":\"255\",\"protocol\":\"2\"},\
             {\"priority\":32765,\"src\":\"all\",\"iif\":\"ens6\",\"table\":\"7\",\"protocol\":\"3\"},\
             {\"priority\":32766,\"src\":\"all\",\"table\":\"254\",\"protocol\":\"2\"}]\n",
        )],
        inet6: None,
        device: None,
        detail: "rules",
    },
];

/// The frozen inventory of the share's cases.
const REQUIRED: [&str; 36] = [
    "first-capture/scope",
    "first-capture/label",
    "first-capture/peer",
    "first-capture/deprecated",
    "first-capture/unrecognized-word",
    "first-capture/other-table",
    "first-capture/local-table-spoof",
    "first-capture/rule-address",
    "first-capture/rule-device",
    "first-capture/rule-altname",
    "first-capture/ipv6-beyond-link-local",
    "first-capture/ipv6-other-table",
    "first-capture/ipv6-rule-device",
    "between-captures/scope",
    "between-captures/label",
    "between-captures/peer",
    "between-captures/deprecated",
    "between-captures/unrecognized-word",
    "between-captures/other-table",
    "between-captures/local-table-spoof",
    "between-captures/rule-address",
    "between-captures/rule-device",
    "between-captures/rule-altname",
    "between-captures/ipv6-beyond-link-local",
    "between-captures/ipv6-other-table",
    "between-captures/ipv6-rule-device",
    "supported/bind-and-release",
    "record/release-restores-what-it-holds",
    "namespace/addresses-and-routes-up",
    "namespace/down-at-the-minimum-mtu",
    "namespace/maximum-mtu",
    "namespace/rename",
    "namespace/partial-batch-and-retry",
    "namespace/label-falsifier",
    "namespace/refusals",
    "namespace/proxy-lookup",
];

const fn scripted(name: &'static str, run: Run) -> Case {
    Case {
        name,
        deadline: SCRIPTED,
        run,
    }
}

const fn namespace(name: &'static str, id: &'static str) -> Case {
    Case {
        name,
        deadline: NAMESPACE,
        run: Run::Namespace(id),
    }
}

const CASES: [Case; 36] = [
    scripted("first-capture/scope", Run::First(&ATTRIBUTES[0])),
    scripted("first-capture/label", Run::First(&ATTRIBUTES[1])),
    scripted("first-capture/peer", Run::First(&ATTRIBUTES[2])),
    scripted("first-capture/deprecated", Run::First(&ATTRIBUTES[3])),
    scripted(
        "first-capture/unrecognized-word",
        Run::First(&ATTRIBUTES[4]),
    ),
    scripted("first-capture/other-table", Run::First(&ATTRIBUTES[5])),
    scripted(
        "first-capture/local-table-spoof",
        Run::First(&ATTRIBUTES[6]),
    ),
    scripted("first-capture/rule-address", Run::First(&ATTRIBUTES[7])),
    scripted("first-capture/rule-device", Run::First(&ATTRIBUTES[8])),
    scripted("first-capture/rule-altname", Run::First(&ATTRIBUTES[9])),
    scripted(
        "first-capture/ipv6-beyond-link-local",
        Run::First(&ATTRIBUTES[10]),
    ),
    scripted(
        "first-capture/ipv6-other-table",
        Run::First(&ATTRIBUTES[11]),
    ),
    scripted(
        "first-capture/ipv6-rule-device",
        Run::First(&ATTRIBUTES[12]),
    ),
    scripted("between-captures/scope", Run::Between(&ATTRIBUTES[0])),
    scripted("between-captures/label", Run::Between(&ATTRIBUTES[1])),
    scripted("between-captures/peer", Run::Between(&ATTRIBUTES[2])),
    scripted("between-captures/deprecated", Run::Between(&ATTRIBUTES[3])),
    scripted(
        "between-captures/unrecognized-word",
        Run::Between(&ATTRIBUTES[4]),
    ),
    scripted("between-captures/other-table", Run::Between(&ATTRIBUTES[5])),
    scripted(
        "between-captures/local-table-spoof",
        Run::Between(&ATTRIBUTES[6]),
    ),
    scripted(
        "between-captures/rule-address",
        Run::Between(&ATTRIBUTES[7]),
    ),
    scripted("between-captures/rule-device", Run::Between(&ATTRIBUTES[8])),
    scripted(
        "between-captures/rule-altname",
        Run::Between(&ATTRIBUTES[9]),
    ),
    scripted(
        "between-captures/ipv6-beyond-link-local",
        Run::Between(&ATTRIBUTES[10]),
    ),
    scripted(
        "between-captures/ipv6-other-table",
        Run::Between(&ATTRIBUTES[11]),
    ),
    scripted(
        "between-captures/ipv6-rule-device",
        Run::Between(&ATTRIBUTES[12]),
    ),
    scripted(
        "supported/bind-and-release",
        Run::Scripted(supported_bind_and_release),
    ),
    scripted(
        "record/release-restores-what-it-holds",
        Run::Scripted(release_restores_what_the_record_holds),
    ),
    namespace(
        "namespace/addresses-and-routes-up",
        "bind::network_tests::a_namespace_round_trips_addresses_and_routes_on_an_up_link",
    ),
    namespace(
        "namespace/down-at-the-minimum-mtu",
        "bind::network_tests::a_namespace_round_trips_a_down_link_at_the_minimum_ipv4_mtu",
    ),
    namespace(
        "namespace/maximum-mtu",
        "bind::network_tests::a_namespace_round_trips_the_maximum_mtu",
    ),
    namespace(
        "namespace/rename",
        "bind::network_tests::a_namespace_round_trips_onto_a_renamed_device",
    ),
    namespace(
        "namespace/partial-batch-and-retry",
        "bind::network_tests::a_namespace_converges_after_a_partial_batch_and_a_retry",
    ),
    namespace(
        "namespace/label-falsifier",
        "bind::network_tests::a_namespace_custom_label_refuses_the_capture",
    ),
    namespace(
        "namespace/refusals",
        "bind::network_tests::a_namespace_refuses_each_unrepresented_attribute",
    ),
    namespace(
        "namespace/proxy-lookup",
        "bind::network_tests::a_namespace_finds_a_proxy_entry_by_its_key_or_shows_it_absent",
    ),
];

/// Runs `case` on its own thread, or in its own namespace child, and
/// returns once it passes within its deadline. A failed check fails with
/// its panic; a scripted run past the deadline fails as missing evidence;
/// a namespace child past it fails with its outcome.
fn witness(case: &Case) {
    let run = case.run;
    if let Run::Namespace(id) = run {
        spawn_namespace(id, case.deadline, &handed_base());
        return;
    }
    let (done, finished) = mpsc::channel();
    let worker = thread::spawn(move || {
        match run {
            Run::First(attribute) => refused_at_first_capture(attribute),
            Run::Between(attribute) => refused_between_captures(attribute),
            Run::Scripted(run) => run(),
            Run::Namespace(_) => unreachable!("namespace cases run in a child"),
        }
        let _ = done.send(());
    });
    match finished.recv_timeout(case.deadline) {
        Ok(()) => worker.join().unwrap(),
        Err(RecvTimeoutError::Disconnected) => {
            std::panic::resume_unwind(worker.join().unwrap_err())
        }
        Err(RecvTimeoutError::Timeout) => panic!(
            "{} gave no witness within {:?}: missing evidence",
            case.name, case.deadline
        ),
    }
}

/// Witnesses every declared namespace case, or every scripted one, and
/// checks that each required case of that kind is among them.
fn witness_kind(namespace: bool) {
    let mut witnessed = Vec::new();
    for case in CASES
        .iter()
        .filter(|case| matches!(case.run, Run::Namespace(_)) == namespace)
    {
        witness(case);
        witnessed.push(case.name);
    }
    for required in REQUIRED
        .iter()
        .filter(|name| name.starts_with("namespace/") == namespace)
    {
        assert!(
            witnessed.contains(required),
            "{required} is required but no case witnessed it"
        );
    }
}

fn run_case(name: &str) {
    witness(
        CASES
            .iter()
            .find(|case| case.name == name)
            .unwrap_or_else(|| panic!("{name} is a declared case")),
    );
}

/// The inventory is frozen: every required case is declared once, with a
/// deadline; each attribute case's name is its capture and its attribute's
/// name; every namespace case names its own ignored test.
#[test]
fn the_network_case_inventory_is_frozen() {
    let names: Vec<&str> = CASES.iter().map(|case| case.name).collect();
    assert_eq!(names, REQUIRED);
    let source = include_str!("network_tests.rs");
    let scheduled = guest_namespace_cases();
    let mut expected: Vec<&str> = CASES
        .iter()
        .filter_map(|case| match case.run {
            Run::Namespace(id) => Some(id),
            _ => None,
        })
        .collect();
    expected.push("bind::network_tests::every_namespace_replay_case_is_witnessed");
    expected.sort();
    let mut actual: Vec<&str> = scheduled
        .iter()
        .map(|(id, deadline)| {
            assert_eq!(
                *deadline,
                if id.ends_with("every_namespace_replay_case_is_witnessed") {
                    every_namespace()
                } else {
                    NAMESPACE
                }
            );
            assert!(source.contains(&format!(
                "#[test]\n#[ignore = \"{IGNORE}\"]\nfn {}()",
                id.rsplit("::").next().unwrap()
            )));
            id.as_str()
        })
        .collect();
    actual.sort();
    assert_eq!(actual, expected);
    for case in &CASES {
        assert!(!case.deadline.is_zero(), "{}", case.name);
        match case.run {
            Run::First(attribute) => {
                assert_eq!(case.name, format!("first-capture/{}", attribute.name));
            }
            Run::Between(attribute) => {
                assert_eq!(case.name, format!("between-captures/{}", attribute.name));
            }
            Run::Namespace(id) => {
                let name = id.rsplit("::").next().unwrap();
                assert!(
                    source.contains(&format!("#[test]\n#[ignore = \"{IGNORE}\"]\nfn {name}()")),
                    "{id} is an ignored test of this module"
                );
            }
            Run::Scripted(_) => {}
        }
    }
}

#[test]
fn every_attribute_refusal_case_is_witnessed() {
    witness_kind(false);
}

#[test]
fn each_unrepresented_attribute_refuses_at_the_first_capture_before_any_write() {
    for attribute in &ATTRIBUTES {
        run_case(&format!("first-capture/{}", attribute.name));
    }
}

#[test]
fn each_unrepresented_attribute_between_the_captures_rolls_the_controller_back() {
    for attribute in &ATTRIBUTES {
        run_case(&format!("between-captures/{}", attribute.name));
    }
}

#[test]
fn a_supported_configuration_binds_and_releases_its_projection() {
    run_case("supported/bind-and-release");
}

#[test]
fn a_release_restores_what_its_record_holds_under_refused_state() {
    run_case("record/release-restores-what-it-holds");
}

/// A combined bind of the fixture's controller and ENI.
fn bind_both(binder: &Binder<FakeKernel>) -> Result<Mappings, BindError> {
    let metadata = FakeMetadata::new();
    let manifest = Fixture::manifest_of(&binder.host);
    binder.bind(&BindRequest {
        device: Some(DeviceRequest::ebs(VOLUME)),
        eni: Some(EniRequest {
            id: ENI,
            peers: &PEERS,
            metadata: &metadata,
        }),
        posture: ALLOWLISTED,
        wc: &manifest,
        others: &[],
    })
}

fn refused_with(attribute: &Attribute, result: &Result<Mappings, BindError>) -> bool {
    matches!(result, Err(BindError::Eni(EniError::Unverifiable(detail))) if *detail == attribute.detail)
}

/// With `attribute` present at the first capture, a combined bind refuses
/// naming it before any driver write, neighbor change or record.
fn refused_at_first_capture(attribute: &'static Attribute) {
    let fixture = scripted_fixture();
    let binder = new_binder(&fixture);
    for (command, output) in attribute.planted() {
        binder
            .kernel
            .outputs
            .borrow_mut()
            .insert(command, Some(output));
    }
    let line = attribute.inet6.unwrap_or_default();
    fixture.file(
        "proc/thread-self/net/if_inet6",
        &format!("{LINK_LOCAL}{line}"),
    );
    let refused = bind_both(&binder);
    assert!(
        refused_with(attribute, &refused),
        "{}: {refused:?}",
        attribute.name
    );
    assert!(untouched(&binder), "{}", attribute.name);
    assert!(neighbors_untouched(&binder), "{}", attribute.name);
    assert!(!mappings_path(&fixture.state_dir()).exists());
}

/// With `attribute` appearing between the captures of a combined bind, the
/// second check refuses naming it after the controller moved; rollback
/// restores the controller and removes the record, and every driver write
/// belongs to the controller.
fn refused_between_captures(attribute: &'static Attribute) {
    let fixture = scripted_fixture();
    let binder = new_binder(&fixture);
    for (command, output) in attribute.planted() {
        // A listing no case scripted reads, at the first capture, as the fixture's own tables
        // print it, and as an empty text where the fixture holds none for it.
        let first = binder.kernel.outputs.borrow().get(&command).cloned();
        let first = first.or_else(|| binder.kernel.listed6(&command).map(Some));
        binder.kernel.queued.borrow_mut().insert(
            command,
            [first.unwrap_or(Some(String::new())), Some(output)].into(),
        );
    }
    let table = fixture.root.join("proc/thread-self/net/if_inet6");
    // Written through the fixture, which lays the route table a kernel holds beside an address
    // table (`Fixture::routed6`); the write between the captures changes the address table alone.
    fixture.file("proc/thread-self/net/if_inet6", LINK_LOCAL);
    if let Some(line) = attribute.inet6 {
        // The controller's bind to `vfio-pci` falls between the captures of a combined bind.
        binder.kernel.after_write.replace(Some((
            "vfio-pci/bind",
            Box::new(move || fs::write(table, format!("{LINK_LOCAL}{line}")).unwrap()),
        )));
    }
    let refused = bind_both(&binder);
    assert!(
        refused_with(attribute, &refused),
        "{}: {refused:?}",
        attribute.name
    );
    assert!(
        binder
            .kernel
            .writes
            .borrow()
            .iter()
            .any(|(path, _)| path.contains(BDF)),
        "{}: the controller moved before the second capture",
        attribute.name
    );
    assert!(
        binder
            .kernel
            .writes
            .borrow()
            .iter()
            .all(|(path, value)| !path.contains(ENI_BDF) && value != ENI_BDF),
        "{}: every driver write belongs to the controller",
        attribute.name
    );
    assert_eq!(observed(&fixture, BDF), (Some("nvme".into()), None));
    assert_eq!(observed(&fixture, ENI_BDF), (Some("ena".into()), None));
    assert!(!mappings_path(&fixture.state_dir()).exists());
}

/// A supported configuration binds with its derived words dropped and its
/// lifetimes renewed, and release replays exactly that projection, each
/// command naming the device by its interface index after the link listing
/// that guards that word, with the route read between the addresses and the
/// routes.
fn supported_bind_and_release() {
    let fixture = scripted_fixture();
    let binder = new_binder(&fixture);
    let mut outputs = binder.kernel.outputs.borrow_mut();
    outputs.insert(
        fake_links::address_listing("ens6"),
        Some(fake_links::addressed(
            &fake_links::ens6(),
            &[
                fake_links::ens6_address(),
                Address::inet("10.0.1.6", 24, "ens6")
                    .broadcast("10.0.1.255")
                    .flag("secondary")
                    .flag("noprefixroute"),
            ],
        )),
    );
    outputs.insert(
        SHOW_ROUTE.into(),
        Some(format!(
            "{MAIN_ROUTE}10.9.0.0/16 via 10.0.1.1 metric 50 linkdown\n\
             local 10.0.1.5 table local proto kernel scope host src 10.0.1.5\n\
             broadcast 10.0.1.255 table local proto kernel scope link src 10.0.1.5\n"
        )),
    );
    outputs.insert(SHOW_RULE.into(), Some(DEFAULT_RULES.into()));
    drop(outputs);
    fixture.file("proc/thread-self/net/if_inet6", LINK_LOCAL);
    let mappings = bind_both(&binder).unwrap();
    let net = &mappings.eni.as_ref().unwrap().net;
    assert_eq!(
        net.addresses,
        [
            "10.0.1.5/24 brd 10.0.1.255 metric 1003",
            "10.0.1.6/24 brd 10.0.1.255 noprefixroute"
        ]
    );
    assert_eq!(
        net.routes,
        [MAIN_ROUTE.trim_end(), "10.9.0.0/16 via 10.0.1.1 metric 50"]
    );
    binder.kernel.runs.borrow_mut().clear();
    binder.release(&[]).unwrap();
    let runs = binder.kernel.runs.borrow();
    let replay: Vec<&str> = runs.iter().map(String::as_str).collect();
    assert_eq!(
        replay,
        [
            fake_links::VERSION,
            fake_links::LINKS,
            "ip link set dev if6 mtu 9001",
            "ip link set dev if6 up",
            "ip addr replace 10.0.1.5/24 brd 10.0.1.255 metric 1003 dev if6",
            "ip addr replace 10.0.1.6/24 brd 10.0.1.255 noprefixroute dev if6",
            ROUTE_READ[0],
            ROUTE_READ[1],
            ROUTE_READ[2],
            "ip route replace 10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003 dev if6",
            "ip route replace 10.9.0.0/16 via 10.0.1.1 metric 50 dev if6",
        ]
    );
}

/// A record releases as it stands: the bound record gains the address
/// `10.0.1.7/24` and the route `10.8.0.0/16`, and each kernel output then
/// shows one attribute admission refuses: the addresses a custom label, the
/// IPv4 routes another table, the IPv4 rules one naming `10.0.1.5`, the IPv6
/// routes another table, and the IPv6 address table a site-local address.
/// The route read's own listings show refused state as well: the listing by
/// the device's index a route of another table, and the complete listing a
/// multipath route with a next hop on the device and a route that names no
/// device. Release replays every recorded address and route and shows no
/// address and no rule: of its commands, each one that holds `show` is,
/// by its whole words and in this order, the link listing that guards the
/// device's index word or one of the three listings of the route read,
/// which refuses none of that state.
fn release_restores_what_the_record_holds() {
    let fixture = scripted_fixture();
    let binder = new_binder(&fixture);
    let mut mappings = bind_eni(&binder, None, &FakeMetadata::new()).unwrap();
    let net = &mut mappings.eni.as_mut().unwrap().net;
    net.addresses.push("10.0.1.7/24 brd 10.0.1.255".into());
    net.routes.push("10.8.0.0/16 via 10.0.1.1".into());
    mappings
        .write(&mappings_path(&fixture.state_dir()))
        .unwrap();
    for name in ["label", "other-table", "rule-address", "ipv6-other-table"] {
        let attribute = ATTRIBUTES.iter().find(|a| a.name == name).unwrap();
        for (command, output) in attribute.planted() {
            binder
                .kernel
                .outputs
                .borrow_mut()
                .insert(command, Some(output));
        }
    }
    fixture.file(
        "proc/thread-self/net/if_inet6",
        &format!("{LINK_LOCAL}fec00000000000000000000000000005 03 40 40 80     ens6\n"),
    );
    let other_table = ATTRIBUTES.iter().find(|a| a.name == "other-table").unwrap();
    let mut outputs = binder.kernel.outputs.borrow_mut();
    outputs.insert(ROUTE_READ[0].into(), Some(other_table.outputs[0].1.into()));
    outputs.insert(
        ROUTE_READ[1].into(),
        Some(
            "10.30.0.0/16 \\\tnexthop via 10.0.1.1 dev ens6 weight 1 \\\tnexthop via 10.0.2.1 dev ens5 weight 1 \n\
             10.40.0.0/16 nhid 7 via 10.0.2.1 \n"
                .into(),
        ),
    );
    drop(outputs);
    binder.kernel.runs.borrow_mut().clear();
    binder.release(&[]).unwrap();
    let runs = binder.kernel.runs.borrow();
    let shown: Vec<&str> = runs
        .iter()
        .map(String::as_str)
        .filter(|run| run.contains("show"))
        .collect();
    assert_eq!(
        shown,
        [
            fake_links::LINKS,
            ROUTE_READ[0],
            ROUTE_READ[1],
            ROUTE_READ[2]
        ],
        "{runs:?}"
    );
    for replayed in [
        "ip addr replace 10.0.1.7/24 brd 10.0.1.255 dev if6",
        "ip route replace 10.8.0.0/16 via 10.0.1.1 dev if6",
    ] {
        assert!(
            runs.iter().any(|run| run == replayed),
            "{replayed}: {runs:?}"
        );
    }
    assert!(!mappings_path(&fixture.state_dir()).exists());
}

/// The ignore reason of every namespace case.
const IGNORE: &str =
    "needs the disposable QEMU guest namespace campaign with ip, unshare, mount and umount";

/// Runs the QEMU inventory's exact namespace members after the binder's
/// release. Each member completes its own oracle before its guest witness.
/// A namespace case captures the device's state, and some replay it,
/// through the binder's runner, which starts the first `ip` of its own
/// four directories and reads no `PATH`; a case reaches that capture with
/// no read of the tool's version, which a bind and a release make
/// themselves. So the campaign first reads `ip -V` through that runner,
/// holds the line to the listing's admission and prints it: a guest whose
/// binder would refuse its `ip` for its version fails here, ahead of its
/// first case, while one whose `ip` of an admitted version prints no
/// message of the kernel passes here and fails in the case of the proxy
/// lookup, at that case's premise, and
/// the lane's record shows the version line of the tool a capture starts.
/// The cases' own setup commands and snapshots start the `ip` on `PATH`,
/// so the campaign requires that tool to print the same line ahead of its
/// ready line. The two lines being one shows one version and not one
/// file.
pub(super) fn guest_namespace_campaign() {
    guest_campaign(&|| SysfsKernel.list("ip", &["-V"], ""));
}

/// The campaign of [`guest_namespace_campaign`], with `binder_ip` as the
/// read of `ip -V` through the binder's runner.
fn guest_campaign(binder_ip: &dyn Fn() -> io::Result<String>) {
    let version = match binder_ip() {
        Ok(version) => version,
        Err(error) => panic!("the binder's runner read no version of the guest's ip: {error}"),
    };
    let admitted = super::listing::admitted(&version);
    assert!(
        admitted.is_ok(),
        "the guest's ip is one the binder refuses: {admitted:?} for {version:?}"
    );
    println!("guest-binder: ip version {}", version.trim_end());
    for program in ["unshare", "mount", "umount"] {
        run(program, &["--version"]);
    }
    let on_path = run("ip", &["-V"]);
    assert_eq!(
        on_path, version,
        "the ip on PATH prints another version line than the ip the binder starts"
    );
    println!("guest-binder: namespace tools ready");
    let base = temp_base();
    for (id, deadline) in guest_namespace_cases() {
        spawn_namespace(&id, deadline, &base);
        println!("guest-binder: namespace {id} passed");
    }
}

fn qemu_inventory() -> Value {
    let inventory: Value =
        serde_json::from_str(include_str!("../../../../scripts/test-inventory.json"))
            .expect("the inventory is JSON");
    inventory["qemu"].clone()
}

/// The scheduled members and deadlines embedded from the lane's inventory.
fn guest_namespace_cases() -> Vec<(String, Duration)> {
    qemu_inventory()["namespace_cases"]
        .as_array()
        .expect("namespace_cases is an array")
        .iter()
        .map(|case| {
            let id = case["id"].as_str().expect("id is a string");
            let seconds = case["deadline_seconds"]
                .as_u64()
                .expect("deadline_seconds is a whole number");
            (id.to_owned(), Duration::from_secs(seconds))
        })
        .collect()
}

/// The lane's run-deadline floor adds `member_drain_seconds` (equal to
/// [`exact_child::DRAINS`]) to each member's deadline.
#[test]
fn the_inventory_s_member_drain_covers_both_output_drains_of_a_member() {
    let seconds = qemu_inventory()["member_drain_seconds"]
        .as_u64()
        .expect("member_drain_seconds is a whole number");
    assert_eq!(Duration::from_secs(seconds), exact_child::DRAINS);
}

/// Returns the `PATH` value whose one entry is `dir`.
fn sole_path_entry(dir: &Path) -> Result<String, String> {
    let entry =
        std::env::join_paths([dir]).map_err(|error| format!("{}: {error}", dir.display()))?;
    entry
        .into_string()
        .map_err(|_| format!("{}: bytes outside UTF-8", dir.display()))
}

#[test]
fn a_directory_with_a_separator_or_bytes_outside_utf_8_is_refused_as_a_child_s_path() {
    use std::os::unix::ffi::OsStrExt;
    let dir = Path::new("/home/ab/stubs");
    let path = sole_path_entry(dir).unwrap();
    assert_eq!(std::env::split_paths(&path).collect::<Vec<_>>(), [dir]);
    for refused in [&b"/home/a:b/stubs"[..], b"/home/a\xffb/stubs"] {
        let dir = Path::new(std::ffi::OsStr::from_bytes(refused));
        let entry = sole_path_entry(dir);
        assert!(entry.is_err(), "{}: {entry:?}", dir.display());
    }
}

/// Owns the stub directory of one run. `Drop` removes the directory after a failed row and after the last row.
struct Stubs(PathBuf);

impl Drop for Stubs {
    fn drop(&mut self) {
        let removed = fs::remove_dir_all(&self.0);
        if !thread::panicking() {
            removed.unwrap();
        }
    }
}

/// The variable through which a row of the stub case gives the campaign's
/// child the line its stand-in for the binder's runner reads. A child
/// without it reads a failed run.
const BINDER_IP: &str = "KESTRIKE_STUB_BINDER_IP";

/// One row of the stub case: the tool missing from `PATH`, the line the
/// stand-in for the binder's runner reads (`None` for a failed run), the
/// line the stub `ip` on `PATH` prints, whether the campaign reports its
/// tools ready, and words of the campaign's own refusal on its standard
/// error. The campaign reports the binder's line exactly where the binder
/// admits it.
struct ToolsRow {
    missing: Option<&'static str>,
    binder: Option<&'static str>,
    on_path: &'static str,
    ready: bool,
    refusal: Option<&'static str>,
}

/// The campaign reports its tools ready only where the binder's runner
/// reads a version line the binder admits, each of the four tools stands
/// on `PATH`, and the `ip` there prints the same line. Each row runs the
/// campaign over stub tools on `PATH` and a stand-in for the binder's
/// runner, so the two readings are the row's own and none is the test
/// host's `ip`: one of the four tools missing; a line of iproute2 6.1.0
/// from both, and from the binder's runner alone beside an admitted `ip`
/// on `PATH`, each refused by its number, with a libbpf version and
/// without one; a failed run of the binder's runner; and two admitted
/// lines that differ. The campaign reports the line the binder's runner
/// read, whole, exactly where the binder admits it, and no line
/// otherwise. The two rows with every tool present and
/// one admitted line, at the floor and above it with a libbpf version,
/// report the tools ready and then fail at the first namespace case,
/// which the stub `unshare` does not run: they show readiness alone.
#[test]
fn the_guest_campaign_requires_each_namespace_tool() {
    let id = "bind::network_tests::the_guest_campaign_requires_each_namespace_tool";
    if exact_child::is_child(id) {
        let line = std::env::var(BINDER_IP).ok().map(|line| line + "\n");
        guest_campaign(&|| {
            (line.clone()).ok_or_else(|| io::Error::other("the stand-in runner failed"))
        });
        return;
    }
    const AT_THE_FLOOR: &str = "ip utility, iproute2-6.2.0";
    const ABOVE: &str = "ip utility, iproute2-6.10.0, libbpf 1.3.0";
    const BELOW: &str = "ip utility, iproute2-6.1.0, libbpf 1.3.0";
    const BELOW_BARE: &str = "ip utility, iproute2-6.1.0";
    const REPORT: &str = "guest-binder: ip version ";
    let tools = ["ip", "unshare", "mount", "umount"];
    // The child resolves guest tool names through the stub directory in its `PATH`.
    let base = std::env::var_os("HOME")
        .map_or_else(|| std::env::current_dir().unwrap(), PathBuf::from)
        .join(".tmp/kestrike-network-tests");
    // SAFETY: `libc::geteuid` permits calls from any thread at any time.
    super::binder::prepare_state_dir(&base, unsafe { libc::geteuid() }).unwrap();
    let stubs = Stubs(crate::scratch::own_dir(&base, "guest-tools", 0o700));
    let dir = fs::canonicalize(&stubs.0).unwrap();
    let path = sole_path_entry(&dir).unwrap();
    let row = |binder, on_path, ready, refusal| ToolsRow {
        missing: None,
        binder,
        on_path,
        ready,
        refusal,
    };
    let missing = tools.map(|missing| ToolsRow {
        missing: Some(missing),
        ..row(Some(AT_THE_FLOOR), AT_THE_FLOOR, false, None)
    });
    let below = Some("Below(Version(6, 1, 0))");
    let rows = missing.into_iter().chain([
        row(Some(AT_THE_FLOOR), AT_THE_FLOOR, true, None),
        row(Some(ABOVE), ABOVE, true, None),
        row(Some(BELOW), BELOW, false, below),
        row(Some(BELOW_BARE), BELOW_BARE, false, below),
        row(Some(BELOW), AT_THE_FLOOR, false, below),
        row(None, AT_THE_FLOOR, false, Some("read no version")),
        row(
            Some(AT_THE_FLOOR),
            ABOVE,
            false,
            Some("another version line"),
        ),
    ]);
    for ToolsRow {
        missing,
        binder,
        on_path,
        ready,
        refusal,
    } in rows
    {
        for tool in tools {
            let path = dir.join(tool);
            if Some(tool) == missing {
                let _ = fs::remove_file(path);
            } else {
                let stub = match tool {
                    // The stub answers the one call the campaign makes of it, `ip -V`, alone.
                    "ip" => format!(
                        "#!/bin/sh\n[ \"$#\" -eq 1 ] && [ \"$1\" = -V ] || exit 2\necho '{on_path}'\n"
                    ),
                    _ => "#!/bin/sh\nexit 0\n".to_owned(),
                };
                executable_beside(&path, &stub, || {});
            }
        }
        let mut env = vec![("PATH", OsStr::new(&path))];
        env.extend(binder.map(|line| (BINDER_IP, OsStr::new(line))));
        let outcome = ExactChild::spawn(id, &env)
            .unwrap()
            .finish(Instant::now() + SCRIPTED);
        let named = format!("{missing:?} missing, the binder's {binder:?}, PATH's {on_path:?}");
        let exact_child::Outcome::Failed { stdout, stderr, .. } = &outcome else {
            panic!("{named}: {outcome:?}");
        };
        let readied =
            (stdout.iter()).any(|line| line.contains("guest-binder: namespace tools ready"));
        assert_eq!(readied, ready, "{named}: {outcome:?}");
        // The first report can stand behind the harness's own words on its line.
        let reports: Vec<&str> = (stdout.iter())
            .filter_map(|line| line.split_once(REPORT).map(|(_, reported)| reported))
            .collect();
        let admitted: Vec<&str> = (binder.into_iter())
            .filter(|line| ![BELOW, BELOW_BARE].contains(line))
            .collect();
        assert_eq!(
            reports, admitted,
            "the campaign reports the line of an ip the binder admits, whole and once: {named}: \
             {outcome:?}"
        );
        if let Some(refusal) = refusal {
            assert!(
                stderr.iter().any(|line| line.contains(refusal)),
                "the campaign's own refusal names {refusal:?}: {named}: {outcome:?}"
            );
        }
    }
    drop(stubs);
}

/// The arguments of the `unshare` that runs a namespace child: its own
/// user, network and mount namespaces, mapped to root inside.
const UNSHARE: [&str; 4] = ["--user", "--map-root-user", "--net", "--mount"];

/// [`NAMESPACE_BASE`] names the base directory for the namespace child's sysfs mount point.
const NAMESPACE_BASE: &str = "KESTRIKE_NAMESPACE_BASE";

/// The report a namespace child writes once its case's checks passed.
fn passed(id: &str) -> String {
    format!("passed {id}")
}

/// Runs namespace case `id` in a fresh child under `unshare` [`UNSHARE`] and panics
/// unless that child enters and passes it before `deadline`.
///
/// The child mounts its sysfs under `base`, which it reads from [`NAMESPACE_BASE`].
fn spawn_namespace(id: &str, deadline: Duration, base: &Path) {
    let handed = encode_base(base);
    let outcome = ExactChild::spawn_under(
        "unshare",
        &UNSHARE,
        id,
        &[(NAMESPACE_BASE, OsStr::new(&handed))],
    )
    .unwrap_or_else(|error| panic!("spawn {id} under unshare: {error}"))
    .finish(Instant::now() + deadline);
    assert!(
        exact_child::credited(id, &outcome)
            && matches!(&outcome, exact_child::Outcome::Completed { reports } if reports.contains(&passed(id))),
        "{id} in a namespace child: {outcome:?}"
    );
}

fn encode_base(base: &Path) -> String {
    base.as_os_str()
        .as_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn decode_base(handed: Option<&std::ffi::OsStr>) -> Result<PathBuf, String> {
    let text = handed
        .and_then(std::ffi::OsStr::to_str)
        .filter(|text| !text.is_empty() && text.len() % 2 == 0)
        .filter(|text| {
            text.bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        })
        .ok_or_else(|| format!("{NAMESPACE_BASE} holds no hexadecimal path: {handed:?}"))?;
    let bytes: Vec<u8> = (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
        .collect();
    let base = PathBuf::from(std::ffi::OsString::from_vec(bytes));
    if base.is_absolute() {
        Ok(base)
    } else {
        Err(format!(
            "{NAMESPACE_BASE} names a relative path: {}",
            base.display()
        ))
    }
}

fn handed_base() -> PathBuf {
    decode_base(std::env::var_os(NAMESPACE_BASE).as_deref())
        .unwrap_or_else(|refusal| panic!("{refusal}"))
}

#[test]
fn a_namespace_base_hand_off_keeps_the_path_s_bytes_and_refuses_a_malformed_one() {
    let base = Path::new(std::ffi::OsStr::from_bytes(b"/scratch-\xff/base"));
    assert_eq!(
        decode_base(Some(encode_base(base).as_ref())),
        Ok(base.to_owned())
    );
    for handed in [
        None,
        Some(""),
        Some("2f6"),
        Some("2F61"),
        Some("2fzz"),
        Some("61"),
    ] {
        let refusal = decode_base(handed.map(std::ffi::OsStr::new))
            .expect_err("a malformed or relative hand-off is refused");
        assert!(
            !refusal.contains('\n') && refusal.contains(NAMESPACE_BASE),
            "{refusal}"
        );
    }
}

/// Runs `body` as namespace case `id`: inside the child it mounts the
/// namespace's sysfs and runs `body`; elsewhere it spawns that child.
fn in_namespace(id: &str, body: fn(&Namespace)) {
    if !exact_child::is_child(id) {
        spawn_namespace(id, NAMESPACE, &temp_base());
        return;
    }
    exact_child::report(&exact_child::entered(id));
    let namespace = Namespace::enter();
    body(&namespace);
    exact_child::report(&passed(id));
}

/// The child's namespace: its sysfs mount and the host that reads it.
struct Namespace {
    sys: PathBuf,
    host: Host,
}

impl Namespace {
    fn enter() -> Self {
        let sys = crate::scratch::own_dir(&handed_base(), "bind-namespace-sys", 0o700);
        let mounted = output_quiet(
            Command::new("mount")
                .args(["-t", "sysfs", "sysfs"])
                .arg(&sys),
        )
        .unwrap();
        assert!(
            mounted.status.success(),
            "mount sysfs on {}: {}",
            sys.display(),
            String::from_utf8_lossy(&mounted.stderr)
        );
        assert!(
            sys.join("class/net/lo").exists(),
            "the namespace's sysfs lists its own devices"
        );
        // A replay takes the host's route-step lock in the device lock directory, under `/run`. The
        // child's root is a mapped user, to whom the host's `/run` need not belong, so the child mounts
        // a file system of its own there: its lock directory is its own on every host, and it shares no
        // lock with the host it runs on.
        let run =
            output_quiet(Command::new("mount").args(["-t", "tmpfs", "tmpfs", "/run"])).unwrap();
        assert!(
            run.status.success(),
            "mount tmpfs on /run: {}",
            String::from_utf8_lossy(&run.stderr)
        );
        let mut host = Host::system();
        host.sys = sys.clone();
        Self { sys, host }
    }

    /// The ENI's network state through the production capture and the
    /// system kernel. The capture refuses `Unverifiable("name")` when the
    /// host's uevent counter moves across it, and that one counter counts
    /// the devices the other namespace cases create beside this one. Such a
    /// refusal says nothing about this namespace, so the capture is taken
    /// again until one ends under a still counter or the case's deadline
    /// passes; every other result returns as the capture gave it.
    fn capture(&self, netdev: &str) -> Result<NetState, EniError> {
        let until = Instant::now() + NAMESPACE;
        loop {
            match self.host.net_state(&SysfsKernel, netdev) {
                Err(EniError::Unverifiable("name")) if Instant::now() < until => {}
                result => return result,
            }
        }
    }

    /// Replays `net` onto `netdev` with the production restore batch, under
    /// `kernel`, at the interface index the namespace's sysfs gives `netdev`.
    /// A dummy device has no PCI function, so the case reads the index
    /// itself where release reads it under the recorded function.
    fn replay<K: Kernel>(&self, kernel: K, net: &NetState, netdev: &str) -> Result<(), BindError> {
        let binder = Binder {
            host: self.host.clone(),
            kernel,
            state_dir: self.sys.clone(),
        };
        let index = Host::read(&self.host.sys.join("class/net").join(netdev).join("ifindex"))
            .and_then(|index| index.parse().ok())
            .unwrap_or_else(|| panic!("the namespace's sysfs gives {netdev} an interface index"));
        binder.restore_net_at(&binding(net.clone()), index)
    }
}

impl Drop for Namespace {
    fn drop(&mut self) {
        let _ = status_quiet(Command::new("umount").arg(&self.sys));
        let _ = fs::remove_dir(&self.sys);
    }
}

/// A record whose network state is `net`; replay reads that state and the
/// recorded PCI address.
fn binding(net: NetState) -> EniBinding {
    EniBinding {
        eni: Eni {
            id: ENI.into(),
            mac: [0x0a, 0x11, 0x22, 0x33, 0x44, 0x55],
            ipv4: Ipv4Addr::new(10, 0, 1, 5),
            subnet: "subnet-0".into(),
            cidr: (Ipv4Addr::new(10, 0, 1, 0), 24),
            device_number: 1,
            network_card: 0,
            netdev: "d0".into(),
            bdf: ENI_BDF.into(),
        },
        original_driver: "ena".into(),
        original_override: None,
        net,
        next_hops: Vec::new(),
    }
}

/// Runs `program` with `args` and returns its standard output, panicking on
/// a failed run.
fn run(program: &str, args: &[&str]) -> String {
    let output = output_quiet(Command::new(program).args(args)).unwrap();
    assert!(
        output.status.success(),
        "{program} {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// Runs each line of `script` as one `ip` command.
fn ip(script: &str) {
    for line in script
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
    {
        run("ip", &line.split_whitespace().collect::<Vec<_>>());
    }
}

/// The ENI's MAC in every namespace case, kept across its recreation as a
/// permanent MAC is.
const MAC: &str = "0a:11:22:33:44:55";

/// An unrelated dummy with an address and a route, and a veth pair with an
/// address on `v0`, which every comparison requires unchanged. With
/// `addrgenmode none` the veths carry IPv4 state alone, so duplicate address
/// detection and its late routes leave each snapshot settled.
const OTHERS: &str = "
    link add o0 type dummy
    link set o0 up
    addr add 10.5.0.1/24 dev o0
    route add 10.6.0.0/16 via 10.5.0.2 dev o0
    link add v0 type veth peer name v1
    link set v0 addrgenmode none
    link set v1 addrgenmode none
    link set v0 up
    link set v1 up
    addr add 10.7.0.1/24 dev v0
";

/// Waits until both veths of [`OTHERS`] report their operational state
/// `up`, within the case's deadline, so the first snapshot reads them
/// settled.
fn await_others(namespace: &Namespace) {
    let until = Instant::now() + NAMESPACE;
    let up = |name: &str| {
        fs::read_to_string(namespace.sys.join("class/net").join(name).join("operstate"))
            .is_ok_and(|state| state.trim() == "up")
    };
    while !(up("v0") && up("v1")) {
        assert!(
            Instant::now() < until,
            "the veths reach `up` within the deadline"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

/// Recreates the ENI as a driver rebind does: the device `from` goes away
/// and `to` appears with the same MAC, MTU 1500, the link down and an empty
/// address and route list.
fn rebind(from: &str, to: &str) {
    ip(&format!(
        "link del {from}\nlink add {to} address {MAC} mtu 1500 type dummy"
    ));
}

/// Independent snapshots of the namespace's links, addresses and routes
/// from `ip -j`, normalized by [`normalize`] with the ENI named `eni`.
fn snapshot(eni: &str, before: bool) -> Vec<String> {
    let mut entries = Vec::new();
    for (kind, args) in [
        ("link", &["-j", "link", "show"][..]),
        ("addr", &["-j", "addr", "show"]),
        ("route4", &["-j", "-4", "route", "show", "table", "all"]),
        ("route6", &["-j", "-6", "route", "show", "table", "all"]),
    ] {
        for item in dumped(args) {
            entries.push(format!("{kind} {}", normalize(item, eni, before)));
        }
    }
    entries.sort();
    entries
}

/// `item` with the ENI's entries normalized; every other entry compares
/// raw. The normalization is exactly this list:
///
/// - Order: links and addresses compare by interface, and an interface's
///   addresses and the namespace's routes compare as multisets.
/// - Renamed identity: the ENI's name before and after replay are one name
///   in `ifname`, `label` and route `dev`, and its `ifindex` is dropped,
///   since a rebind creates a new device.
/// - Carrier: the link's `operstate` and `LOWER_UP` flag and the routes'
///   `linkdown` and `dead` flags are dropped, since the kernel derives them.
/// - Lifetimes: replay assigns forever lifetimes, so in the snapshot
///   `before` the capture every IPv4 address's lifetimes read as forever
///   and its `dynamic` flag is dropped; the snapshot after the replay keeps
///   the kernel's lifetimes, so a replay that assigns a finite lifetime
///   differs. The kernel derives `secondary` from address order, which
///   replay keeps, so it compares as printed.
fn normalize(mut item: Value, eni: &str, before: bool) -> Value {
    let Value::Object(fields) = &mut item else {
        panic!("ip prints objects");
    };
    let ours = ["ifname", "dev"]
        .iter()
        .any(|key| fields.get(*key).and_then(Value::as_str) == Some(eni));
    if !ours {
        return item;
    }
    fields.retain(|key, _| !matches!(key.as_str(), "ifindex" | "operstate"));
    for (key, value) in fields.iter_mut() {
        match (key.as_str(), value) {
            ("ifname" | "dev", value) => *value = Value::from("ENI"),
            ("flags", Value::Array(flags)) => flags
                .retain(|flag| !matches!(flag.as_str(), Some("LOWER_UP" | "linkdown" | "dead"))),
            ("addr_info", Value::Array(addresses)) => {
                for address in addresses.iter_mut() {
                    *address = renew(address.take(), eni, before);
                }
                addresses.sort_by_key(Value::to_string);
            }
            _ => {}
        }
    }
    item
}

/// One `addr_info` entry with the ENI's label renamed and, `before` the
/// capture and for IPv4, its lifetimes renewed to forever and its `dynamic`
/// flag dropped.
fn renew(mut address: Value, eni: &str, before: bool) -> Value {
    let Value::Object(fields) = &mut address else {
        panic!("addr_info holds objects");
    };
    let inet = before && fields.get("family").and_then(Value::as_str) == Some("inet");
    if inet {
        fields.remove("dynamic");
    }
    for (key, value) in fields.iter_mut() {
        match key.as_str() {
            "label" if value.as_str() == Some(eni) => *value = Value::from("ENI"),
            "valid_life_time" | "preferred_life_time" if inet => *value = Value::from(u32::MAX),
            _ => {}
        }
    }
    address
}

/// Captures the ENI `d0` after `setup`, rebinds it as `renamed`, replays
/// the capture and requires the normalized snapshots equal, returning the
/// capture.
fn round_trip(namespace: &Namespace, setup: &str, renamed: &str) -> NetState {
    ip(OTHERS);
    await_others(namespace);
    ip(&format!("link add d0 address {MAC} type dummy\n{setup}"));
    let before = snapshot("d0", true);
    let net = namespace.capture("d0").unwrap();
    rebind("d0", renamed);
    namespace.replay(SysfsKernel, &net, renamed).unwrap();
    assert_eq!(before, snapshot(renamed, false));
    net
}

/// The entries of a [`snapshot`] that are the ENI's, which [`normalize`]
/// named `ENI`, and those of every other device.
fn split_eni(entries: Vec<String>) -> (Vec<String>, Vec<String>) {
    entries.into_iter().partition(|entry| {
        [r#""ifname":"ENI""#, r#""dev":"ENI""#]
            .iter()
            .any(|named| entry.contains(named))
    })
}

/// The main-table IPv4 routes to `destination` under `metric`, 0 for a
/// route that lists none, and no type of service, in the order the kernel
/// lists them, the routes of one key first to last: each one's device and
/// its gateway, where it has one. `routes` is one `ip -j` dump of the main
/// table ([`main_routes`]).
fn holders(routes: &[Value], destination: &str, metric: u64) -> Vec<(String, Option<String>)> {
    let under_the_key = |route: &&Value| {
        route.get("dst").and_then(Value::as_str) == Some(destination)
            && route.get("metric").map_or(Some(0), Value::as_u64) == Some(metric)
            && route.get("tos").is_none()
    };
    let word = |route: &Value, key: &str| route.get(key).and_then(Value::as_str).map(str::to_owned);
    (routes.iter().filter(under_the_key))
        .map(|route| {
            (
                word(route, "dev").unwrap_or_default(),
                word(route, "gateway"),
            )
        })
        .collect()
}

/// The entries one `ip -j` dump prints, where `args` holds every word
/// behind `ip`, `-j` among them.
fn dumped(args: &[&str]) -> Vec<Value> {
    let output = run("ip", args);
    let Ok(Value::Array(entries)) = serde_json::from_str(&output) else {
        panic!("ip {args:?} prints a JSON array: {output}");
    };
    entries
}

/// The namespace's main-table IPv4 routes, as one `ip -j` dump prints them.
fn main_routes() -> Vec<Value> {
    dumped(&["-j", "-4", "route", "show", "table", "main"])
}

/// What `ip` prints on standard error for `command`, which must fail.
fn ip_refuses(command: &str) -> String {
    let output = output_quiet(Command::new("ip").args(command.split_whitespace())).unwrap();
    assert!(!output.status.success(), "ip takes {command}");
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// A second round trip of the ENI `d0` in the namespace [`round_trip`]
/// left, whose replay recorded `first`, beside routes another device holds
/// under the keys of two of the ENI's recorded routes.
///
/// The ENI is captured again and rebound. A second dummy, `s0`, then gains
/// an address in the ENI's first subnet at the metric of the ENI's address
/// there, whose prefix route stands under the key of the ENI's, and a route
/// through that subnet's router under the key of the ENI's route to
/// `10.9.0.0/16`. The other device gains them behind the rebind, where the
/// ENI's own routes are gone: that is the order a returned device meets,
/// and a capture refuses a host route under the key of a route of the ENI.
/// A snapshot behind that gain holds every other device's state. The
/// replay must end `Ok`, leave the ENI's entries as the snapshot before the
/// capture holds them, and leave every other device's entries, the second
/// dummy's two routes among them, as the snapshot behind the gain holds
/// them. The kernel refuses a `route replace` of the ENI's prefix route in
/// that state, and a replace of its route to `10.9.0.0/16` would write
/// over the second dummy's. A second replay of the record then finds the
/// appended route on the ENI and must end `Ok` over the same two
/// comparisons, as a release that runs again does.
///
/// The routes of each of the two keys are read by their parsed destination
/// and metric, in the kernel's order: the second dummy's alone ahead of the
/// replay, and behind each replay the second dummy's ahead of the ENI's.
/// Behind the replays the kernel answers `File exists` to a replace of the
/// ENI's prefix route and to an append of its route to `10.9.0.0/16`, the
/// two answers the scripted cases of a release take from their fake
/// kernel, and the routes of both keys stand as they stood.
fn round_trip_beside_same_key_routes(namespace: &Namespace, first: &NetState) {
    // The two keys, each with the gateway of its routes: the prefix routes have none.
    const KEYS: [(&str, u64, Option<&str>); 2] = [
        ("10.0.1.0/24", 1003, None),
        ("10.9.0.0/16", 0, Some("10.0.1.1")),
    ];
    // The routes of each key as `devices` hold them, in the kernel's order.
    let held = |devices: &[&str]| {
        let routes = main_routes();
        KEYS.map(|(destination, metric, gateway)| {
            let expected: Vec<_> = (devices.iter())
                .map(|device| ((*device).to_owned(), gateway.map(str::to_owned)))
                .collect();
            (holders(&routes, destination, metric), expected)
        })
    };
    let captured = snapshot("d0", true);
    let net = namespace.capture("d0").unwrap();
    assert!(
        net.same_configuration(first),
        "the replayed state captures as the record it was replayed from: {net:?} against {first:?}"
    );
    for recorded in [
        "10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003",
        "10.9.0.0/16 via 10.0.1.1",
    ] {
        assert!(
            net.routes.iter().any(|route| route == recorded),
            "premise: the record holds {recorded}: {:?}",
            net.routes
        );
    }
    rebind("d0", "d0");
    ip("link add s0 type dummy
        link set s0 up
        addr add 10.0.1.7/24 metric 1003 dev s0
        route add 10.9.0.0/16 via 10.0.1.1 dev s0");
    let (_, beside) = split_eni(snapshot("d0", false));
    for (found, expected) in held(&["s0"]) {
        assert_eq!(
            found, expected,
            "premise: the second dummy alone holds a route of each key, the gateway route through \
             the subnet's router: {beside:?}"
        );
    }
    let captured = split_eni(captured).0;
    for replay in ["the replay", "a second replay"] {
        namespace.replay(SysfsKernel, &net, "d0").unwrap();
        let (ours, others) = split_eni(snapshot("d0", false));
        assert_eq!(
            captured, ours,
            "the ENI's state as captured, behind {replay}"
        );
        assert_eq!(
            beside, others,
            "every other device's state as it stood, behind {replay}"
        );
        for (found, expected) in held(&["s0", "d0"]) {
            assert_eq!(
                found, expected,
                "the ENI's route of each key behind the second dummy's, behind {replay}"
            );
        }
    }
    for refused in [
        "route replace 10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003 dev d0",
        "route append 10.9.0.0/16 via 10.0.1.1 dev d0",
    ] {
        let answer = ip_refuses(refused);
        assert!(
            answer.contains("File exists"),
            "premise of the scripted cases: the kernel answers `File exists` to ip {refused}: {answer}"
        );
    }
    for (found, expected) in held(&["s0", "d0"]) {
        assert_eq!(
            found, expected,
            "a refused command changes no route of a key"
        );
    }
}

/// Several addresses in two subnets, primary and secondary, with `metric`,
/// `noprefixroute`, a finite lifetime and a broadcast, and several routes,
/// round-trip on an up link at MTU 9001. Three of the routes form a chain
/// the kernel lists in the reverse of the order release replays: a route
/// through a gateway that only a link-scope route reaches, that link-scope
/// route, through a gateway that only a host-scope route reaches, and the
/// host-scope route. Two more carry metrics release replays. The replayed
/// state then round-trips a second time beside another device's routes
/// under the keys of the ENI's prefix route and of one of its gateway
/// routes, with that device's routes left as they stood.
#[test]
#[ignore = "needs the disposable QEMU guest namespace campaign with ip, unshare, mount and umount"]
fn a_namespace_round_trips_addresses_and_routes_on_an_up_link() {
    in_namespace(
        "bind::network_tests::a_namespace_round_trips_addresses_and_routes_on_an_up_link",
        |namespace| {
            let net = round_trip(
                namespace,
                "link set d0 mtu 9001
                 link set d0 up
                 addr add 10.0.1.5/24 brd + metric 1003 dev d0 valid_lft 3000 preferred_lft 2000
                 addr add 10.0.1.6/24 dev d0
                 addr add 10.0.2.5/24 noprefixroute dev d0
                 route add 10.9.0.0/16 via 10.0.1.1 dev d0
                 route add 10.10.0.0/16 via 10.0.1.1 metric 50 dev d0
                 route add 10.11.0.0/16 dev d0 scope link
                 route add 10.0.9.1 dev d0 scope host
                 route add 10.0.8.0/24 via 10.0.9.1 dev d0 scope link
                 route add 10.0.0.0/9 via 10.0.8.1 dev d0
                 route add 10.12.0.0/16 via 10.0.1.1 dev d0 mtu lock 1400 advmss 1360 window 3000 initcwnd 10 hoplimit 60
                 route add 10.13.0.0/16 via 10.0.1.1 dev d0 ssthresh 20 cwnd 10 initrwnd 20 reordering 5 quickack 1 features ecn",
                "d0",
            );
            assert_eq!(net.addresses.len(), 3);
            assert!(net.routes.len() >= 9, "{:?}", net.routes);
            for metric in [
                "mtu lock 1400",
                "advmss 1360",
                "window 3000",
                "initcwnd 10",
                "hoplimit 60",
                "ssthresh 20",
                "cwnd 10",
                "initrwnd 20",
                "reordering 5",
                "quickack 1",
                "features ecn",
            ] {
                assert!(
                    net.routes.iter().any(|route| route.contains(metric)),
                    "{metric} is not recorded: {:?}",
                    net.routes
                );
            }
            let at = |route: &str| {
                net.routes
                    .iter()
                    .position(|listed| listed.starts_with(route))
                    .unwrap_or_else(|| panic!("{route} is not recorded: {:?}", net.routes))
            };
            assert!(
                at("10.0.0.0/9 via 10.0.8.1") < at("10.0.8.0/24 via 10.0.9.1")
                    && at("10.0.8.0/24 via 10.0.9.1") < at("10.0.9.1 scope host"),
                "the listing puts the route through each gateway ahead of the gateway's route: {:?}",
                net.routes
            );
            round_trip_beside_same_key_routes(namespace, &net);
        },
    );
}

/// A down link at MTU 68, the IPv4 minimum, which also disables IPv6 on
/// the device, round-trips with its addresses.
#[test]
#[ignore = "needs the disposable QEMU guest namespace campaign with ip, unshare, mount and umount"]
fn a_namespace_round_trips_a_down_link_at_the_minimum_ipv4_mtu() {
    in_namespace(
        "bind::network_tests::a_namespace_round_trips_a_down_link_at_the_minimum_ipv4_mtu",
        |namespace| {
            let net = round_trip(
                namespace,
                "link set d0 mtu 68
                 addr add 10.0.1.5/24 brd + dev d0
                 addr add 10.0.3.5/24 metric 7 dev d0",
                "d0",
            );
            assert!(!net.up);
            assert_eq!(net.mtu.get(), 68);
        },
    );
}

/// MTU 65535 round-trips on an up link.
#[test]
#[ignore = "needs the disposable QEMU guest namespace campaign with ip, unshare, mount and umount"]
fn a_namespace_round_trips_the_maximum_mtu() {
    in_namespace(
        "bind::network_tests::a_namespace_round_trips_the_maximum_mtu",
        |namespace| {
            let net = round_trip(
                namespace,
                "link set d0 mtu 65535
                 link set d0 up
                 addr add 10.0.1.5/24 dev d0",
                "d0",
            );
            assert_eq!(net.mtu.get(), 65535);
        },
    );
}

/// The device returns under an enumerated name, and the replay onto it
/// restores the state, its label renamed with it.
#[test]
#[ignore = "needs the disposable QEMU guest namespace campaign with ip, unshare, mount and umount"]
fn a_namespace_round_trips_onto_a_renamed_device() {
    in_namespace(
        "bind::network_tests::a_namespace_round_trips_onto_a_renamed_device",
        |namespace| {
            round_trip(
                namespace,
                "link set d0 up
                 addr add 10.0.1.5/24 brd + metric 1003 dev d0
                 route add 10.9.0.0/16 via 10.0.1.1 dev d0",
                "eth0",
            );
        },
    );
}

/// A kernel whose next `ip -batch -` applies only its first `keep`
/// commands and then fails, as `ip` stops at a failed command; every other
/// call goes to the system kernel, but for a run that holds a file, which
/// the trait's body refuses: no `Partial` reaches one, because its replay
/// fails at the cut.
struct Partial {
    real: SysfsKernel,
    keep: Cell<Option<usize>>,
}

impl Partial {
    fn keeping(keep: usize) -> Self {
        Self {
            real: SysfsKernel,
            keep: Cell::new(Some(keep)),
        }
    }
}

struct Cut<'k> {
    started: Box<dyn Started + 'k>,
    keep: usize,
}

impl Started for Cut<'_> {
    fn feed<'s>(self: Box<Self>, input: &str) -> Box<dyn Fed + 's>
    where
        Self: 's,
    {
        let prefix: String =
            input
                .lines()
                .take(self.keep)
                .fold(String::new(), |mut prefix, line| {
                    let _ = writeln!(prefix, "{line}");
                    prefix
                });
        Box::new(Failing(self.started.feed(&prefix)))
    }
}

/// The error a [`Partial`] batch ends with once its kept commands have run.
const CUT: &str = "the batch stopped at a failed command";

/// A batch fed its kept commands, which fails once they have run.
struct Failing<'k>(Box<dyn Fed + 'k>);

impl Fed for Failing<'_> {
    fn finish(self: Box<Self>) -> io::Result<String> {
        self.0.finish()?;
        Err(io::Error::other(CUT))
    }
}

/// Whether `replayed` failed at its `network` step with the error a
/// [`Partial`] batch ends with ([`CUT`]): the replay returns the cut's
/// error. What ran behind the cut is not read here; the cases read the
/// namespace for it, which holds the batch's prefix alone.
fn returned_the_cut_s_error(replayed: &Result<(), BindError>) -> bool {
    matches!(
        replayed,
        Err(BindError::Step {
            step: "network",
            error: Some(cause),
            ..
        }) if cause.kind() == io::ErrorKind::Other && cause.to_string() == CUT
    )
}

impl Kernel for Partial {
    fn write(&self, path: &Path, value: &str) -> io::Result<()> {
        self.real.write(path, value)
    }

    fn start<'k>(&'k self, program: &str, args: &[&str]) -> io::Result<Box<dyn Started + 'k>> {
        let started = self.real.start(program, args)?;
        // The link listing that precedes a batch leaves the cut in place.
        if !matches!(args, ["-batch", "-"]) {
            return Ok(started);
        }
        match self.keep.take() {
            Some(keep) => Ok(Box::new(Cut { started, keep })),
            None => Ok(started),
        }
    }

    /// A listing run is the real kernel's listing run, which fails on a
    /// listing `ip` flags as interrupted: no batch that writes is one.
    fn start_listing<'k>(
        &'k self,
        program: &str,
        args: &[&str],
        stdout: Option<usize>,
    ) -> io::Result<Box<dyn Started + 'k>> {
        self.real.start_listing(program, args, stdout)
    }

    /// A settled listing run is the real kernel's settled listing run,
    /// which runs `ip` again until two runs that count under `census`
    /// agree and hold each line of the runs before them.
    fn start_settled_listing<'k>(
        &'k self,
        program: &str,
        args: &[&str],
        census: Option<Box<Census<'k>>>,
    ) -> io::Result<Box<dyn Started + 'k>> {
        self.real.start_settled_listing(program, args, census)
    }

    fn solicit(&self, netdev: &str, hop: Ipv4Addr) -> io::Result<()> {
        self.real.solicit(netdev, hop)
    }

    fn settle(&self, interval: Duration) {
        self.real.settle(interval);
    }

    fn now(&self) -> Instant {
        self.real.now()
    }

    fn open_group(&self, path: &Path) -> io::Result<fs::File> {
        self.real.open_group(path)
    }

    fn group_status(&self, group: &fs::File) -> io::Result<u32> {
        self.real.group_status(group)
    }

    fn open_device(&self, node: &Path, claim: bool) -> io::Result<fs::File> {
        self.real.open_device(node, claim)
    }

    fn device_geometry(&self, device: &fs::File) -> io::Result<(u32, u64)> {
        self.real.device_geometry(device)
    }

    fn block_size(&self, device: &fs::File) -> io::Result<u32> {
        self.real.block_size(device)
    }

    fn set_block_size(&self, device: &fs::File, size: u32) -> io::Result<()> {
        self.real.set_block_size(device, size)
    }

    fn sync_device(&self, device: &fs::File) -> io::Result<()> {
        self.real.sync_device(device)
    }
}

/// A batch that stops after the MTU under the enumerated name, a rename by
/// udev, and a rerun under the new name converge; a batch that stops after
/// the first address and a rerun under the same name converge too.
#[test]
#[ignore = "needs the disposable QEMU guest namespace campaign with ip, unshare, mount and umount"]
fn a_namespace_converges_after_a_partial_batch_and_a_retry() {
    in_namespace(
        "bind::network_tests::a_namespace_converges_after_a_partial_batch_and_a_retry",
        |namespace| {
            ip(OTHERS);
            await_others(namespace);
            ip(&format!(
                "link add d0 address {MAC} type dummy
                 link set d0 mtu 9001
                 link set d0 up
                 addr add 10.0.1.5/24 brd + metric 1003 dev d0
                 addr add 10.0.2.5/24 noprefixroute dev d0
                 route add 10.9.0.0/16 via 10.0.1.1 dev d0"
            ));
            let before = snapshot("d0", true);
            let net = namespace.capture("d0").unwrap();
            rebind("d0", "eth0");
            let cut = namespace.replay(Partial::keeping(1), &net, "eth0");
            assert!(
                returned_the_cut_s_error(&cut),
                "the replay returns the cut batch's error as its network step's: {cut:?}"
            );
            assert_eq!(
                fs::read_to_string(namespace.sys.join("class/net/eth0/mtu")).unwrap(),
                "9001\n",
                "the batch's prefix applied"
            );
            let flags = fs::read_to_string(namespace.sys.join("class/net/eth0/flags")).unwrap();
            let flags = u32::from_str_radix(flags.trim().trim_start_matches("0x"), 16).unwrap();
            assert_eq!(flags & 1, 0, "the link stays down after the MTU alone");
            assert_eq!(run("ip", &["-4", "-o", "addr", "show", "dev", "eth0"]), "");
            ip("link set dev eth0 name ens6");
            namespace.replay(SysfsKernel, &net, "ens6").unwrap();
            assert_eq!(before, snapshot("ens6", false));
            rebind("ens6", "ens6");
            let cut = namespace.replay(Partial::keeping(3), &net, "ens6");
            assert!(
                returned_the_cut_s_error(&cut),
                "the replay returns the cut batch's error as its network step's: {cut:?}"
            );
            // One line of the listing reads `<index>: <device>    inet <address>/<length> ...`.
            let listed = run("ip", &["-4", "-o", "addr", "show", "dev", "ens6"]);
            let addresses: Vec<&str> = (listed.lines())
                .filter_map(|line| {
                    let mut words = line.split_whitespace().skip_while(|word| *word != "inet");
                    words.nth(1)
                })
                .collect();
            assert_eq!(
                (addresses.as_slice(), listed.lines().count()),
                (&["10.0.1.5/24"][..], 1),
                "the batch's prefix assigned its first address, 10.0.1.5/24, and no other: {listed}"
            );
            namespace.replay(SysfsKernel, &net, "ens6").unwrap();
            assert_eq!(before, snapshot("ens6", false));
        },
    );
}

/// An address labeled `d0:x`, which the capture's projection would drop,
/// refuses the capture, while the independent snapshot shows the kernel
/// holding that label; the same address with the device's own label is
/// captured.
#[test]
#[ignore = "needs the disposable QEMU guest namespace campaign with ip, unshare, mount and umount"]
fn a_namespace_custom_label_refuses_the_capture() {
    in_namespace(
        "bind::network_tests::a_namespace_custom_label_refuses_the_capture",
        |namespace| {
            ip(&format!(
                "link add d0 address {MAC} type dummy
                 link set d0 up
                 addr add 10.0.1.5/24 dev d0
                 addr add 10.0.1.7/24 dev d0 label d0:x"
            ));
            assert!(
                run("ip", &["-j", "addr", "show", "dev", "d0"]).contains("\"label\":\"d0:x\""),
                "the kernel holds the label"
            );
            assert_eq!(
                namespace.capture("d0"),
                Err(EniError::Unverifiable("label"))
            );
            ip("addr del 10.0.1.7/24 dev d0\naddr add 10.0.1.7/24 dev d0");
            assert_eq!(namespace.capture("d0").unwrap().addresses.len(), 2);
        },
    );
}

/// Each unrepresented attribute set in the real kernel refuses the capture
/// with the detail that names it, IPv6 routes and rules and rules naming
/// the device's altname included, and removing it admits the device again.
/// The last two attributes are an IPv4 rule made by an alternative name
/// that is then taken off the device, by `iif` and by `oif`: the kernel
/// lists it with no mark of a detached name, no link holds the name, and
/// the capture refuses with `rules` until the rule is removed.
/// Ahead of them, while the namespace holds no IPv6 address, an IPv6 route
/// that the kernel lists and no listing's `table` word shows refuses with
/// `tables`, and its removal admits the device
/// ([`an_ipv6_route_refuses_in_a_namespace_with_no_ipv6_address`]).
#[test]
#[ignore = "needs the disposable QEMU guest namespace campaign with ip, unshare, mount and umount"]
fn a_namespace_refuses_each_unrepresented_attribute() {
    in_namespace(
        "bind::network_tests::a_namespace_refuses_each_unrepresented_attribute",
        |namespace| {
            an_ipv6_route_refuses_in_a_namespace_with_no_ipv6_address(namespace);
            ip(&format!(
                "link add d0 address {MAC} type dummy
                 link property add dev d0 altname eniA
                 link set d0 up
                 addr add 10.0.1.5/24 dev d0"
            ));
            let first = namespace.capture("d0");
            assert!(first.is_ok(), "{first:?}");
            ip("nexthop add id 9 via 10.0.1.1 dev d0
                link set d0 alias uplink
                link set d0 group 7
                link set d0 txqueuelen 500");
            assert_eq!(
                namespace.capture("d0"),
                first,
                "an unreferenced nexthop object, an alias, a group and a queue length"
            );
            ip("nexthop del id 9");
            // These host routes belong to no device, and the last goes through another device's nexthop object.
            ip("route add blackhole 10.99.0.0/16
                route add unreachable 10.98.0.0/16 metric 5
                route add prohibit 10.97.0.0/16 table 7
                link add d1 type dummy
                link set d1 up
                addr add 10.1.1.5/24 dev d1
                nexthop add id 8 via 10.1.1.1 dev d1
                route add blackhole 10.95.0.0/16 nhid 8");
            assert_eq!(
                namespace.capture("d0"),
                first,
                "host routes of a device-less type, in main and in another table"
            );
            ip("route del blackhole 10.99.0.0/16
                route del unreachable 10.98.0.0/16 metric 5
                route del prohibit 10.97.0.0/16 table 7
                route del 10.95.0.0/16
                nexthop del id 8
                link del d1");
            // A device created after this write starts with IPv6 disabled, as the returned ENI would, and
            // the kernel takes no IPv6 gateway on it. `d0` keeps IPv6 and the route.
            let new_devices = "/proc/sys/net/ipv6/conf/default/disable_ipv6";
            ip("route add 10.22.0.0/16 via inet6 fe80::1 dev d0");
            assert!(namespace.capture("d0").is_ok(), "an IPv6 gateway");
            fs::write(new_devices, "1").unwrap();
            assert_eq!(
                namespace.capture("d0"),
                Err(EniError::Unverifiable("routes")),
                "an IPv6 gateway where a new device starts with IPv6 disabled"
            );
            ip("link add d2 type dummy\nlink set d2 up");
            assert!(
                !output_quiet(
                    Command::new("ip")
                        .args("route add 10.23.0.0/16 via inet6 fe80::1 dev d2".split(' '))
                )
                .unwrap()
                .status
                .success(),
                "the kernel took an IPv6 gateway on a device with IPv6 disabled"
            );
            ip("link del d2");
            fs::write(new_devices, "0").unwrap();
            ip("route del 10.22.0.0/16");
            assert!(namespace.capture("d0").is_ok());
            let cases = [
                (
                    "addr add 10.0.3.5/24 scope link dev d0",
                    "addr del 10.0.3.5/24 dev d0",
                    "scope",
                ),
                (
                    "addr add 10.0.2.5 peer 10.0.2.6/32 dev d0",
                    "addr del 10.0.2.5 peer 10.0.2.6/32 dev d0",
                    "peer",
                ),
                (
                    "addr add 10.0.4.5/24 dev d0 valid_lft 300 preferred_lft 0",
                    "addr del 10.0.4.5/24 dev d0",
                    "deprecated",
                ),
                (
                    "route add 10.8.0.0/16 via 10.0.1.1 dev d0 table 7",
                    "route del 10.8.0.0/16 table 7",
                    "routes",
                ),
                (
                    "route add local 10.0.1.5 dev d0 table local proto kernel scope host src 10.0.1.5 metric 7",
                    "route del local 10.0.1.5 dev d0 table local metric 7",
                    "routes",
                ),
                (
                    "route add 10.8.0.0/16 via 10.0.1.1 dev d0 rto_min 40ms",
                    "route del 10.8.0.0/16",
                    "routes",
                ),
                (
                    "route add 10.8.0.0/16 via 10.0.1.1 dev d0 rtt 300ms",
                    "route del 10.8.0.0/16",
                    "routes",
                ),
                (
                    "route add local 10.5.5.5 dev d0 table main",
                    "route del local 10.5.5.5 dev d0 table main",
                    "routes",
                ),
                (
                    "route add 10.7.0.0/16 dev d0 scope global",
                    "route del 10.7.0.0/16",
                    "routes",
                ),
                (
                    "route add 10.9.0.0/16 via 10.0.1.1 dev d0\nroute append 10.9.0.0/16 via 10.0.1.2 dev d0",
                    "route del 10.9.0.0/16 via 10.0.1.2 dev d0\nroute del 10.9.0.0/16",
                    "routes",
                ),
                (
                    "route add blackhole 10.8.0.0/16 metric 5\nroute append 10.8.0.0/16 via 10.0.1.1 dev d0 metric 5",
                    "route del 10.8.0.0/16 via 10.0.1.1 dev d0 metric 5\nroute del blackhole 10.8.0.0/16 metric 5",
                    "routes",
                ),
                (
                    "route add blackhole 10.96.0.0/16 src 10.0.1.5",
                    "route del blackhole 10.96.0.0/16",
                    "routes",
                ),
                (
                    "addr add 10.0.5.5/24 dev d0\nroute add 10.20.0.0/16 via 10.0.5.1 dev d0\naddr del 10.0.5.5/24 dev d0",
                    "route del 10.20.0.0/16",
                    "routes",
                ),
                (
                    "addr add 10.0.6.5/24 noprefixroute dev d0\naddr add 10.0.6.6/24 dev d0\nroute add 10.0.6.0/24 dev d0 scope link\nroute add 10.21.0.0/16 via 10.0.6.1 dev d0\nroute del 10.0.6.0/24 dev d0",
                    "route del 10.21.0.0/16\naddr del 10.0.6.6/24 dev d0\naddr del 10.0.6.5/24 dev d0",
                    "routes",
                ),
                (
                    "link add d3 type dummy\nlink set d3 up\naddr add 10.3.1.5/24 dev d3\nroute add 10.30.0.0/16 via 10.0.1.1 dev d0 metric 7\nroute append 10.30.0.0/16 via 10.3.1.1 dev d3 metric 7",
                    "route del 10.30.0.0/16 via 10.0.1.1 dev d0 metric 7\nlink del d3",
                    "routes",
                ),
                (
                    "link add d3 type dummy\nlink set d3 up\naddr add 10.3.1.5/24 dev d3\nroute add 10.31.0.0/16 via 10.3.1.1 dev d3 src 10.0.1.5",
                    "link del d3",
                    "routes",
                ),
                (
                    "link add d3 type dummy\nlink set d3 up\naddr add 10.0.1.9/24 dev d3",
                    "link del d3",
                    "routes",
                ),
                (
                    "addr add 192.0.2.1/0 dev d0\nroute add 198.51.100.0/24 dev d0 scope link\nroute add 10.24.0.0/16 via 198.51.100.1 dev d0\nroute del 198.51.100.0/24 dev d0",
                    "route del 10.24.0.0/16\naddr del 192.0.2.1/0 dev d0",
                    "routes",
                ),
                (
                    "route add 10.22.0.0/16 via inet6 fe80::1 dev d0\nlink set d0 mtu 1279",
                    "route del 10.22.0.0/16\nlink set d0 mtu 1500",
                    "routes",
                ),
                (
                    "rule add from 10.0.1.5 lookup 7",
                    "rule del from 10.0.1.5 lookup 7",
                    "rules",
                ),
                (
                    "rule add iif d0 lookup 7",
                    "rule del iif d0 lookup 7",
                    "rules",
                ),
                (
                    "-6 addr add 2001:db8::5/64 dev d0 nodad",
                    "-6 addr del 2001:db8::5/64 dev d0",
                    "ipv6",
                ),
                (
                    "-6 addr add fe80::5/64 dev d0 nodad",
                    "-6 addr del fe80::5/64 dev d0",
                    "ipv6",
                ),
                (
                    "-6 route add 2001:db8::/64 dev d0 table 7",
                    "-6 route del 2001:db8::/64 dev d0 table 7",
                    "routes",
                ),
                (
                    "-6 route add 2001:db8:1::/64 dev d0",
                    "-6 route del 2001:db8:1::/64 dev d0",
                    "routes",
                ),
                (
                    "-6 route add 2001:db8::/128 dev d0",
                    "-6 route del 2001:db8::/128 dev d0",
                    "routes",
                ),
                (
                    "nexthop add id 5 via 10.0.1.1 dev d0\nroute add 10.5.0.0/16 nhid 5",
                    "route del 10.5.0.0/16\nnexthop del id 5",
                    "routes",
                ),
                (
                    "-6 rule add iif d0 lookup 7",
                    "-6 rule del iif d0 lookup 7",
                    "rules",
                ),
                (
                    "rule add oif eniA lookup 7",
                    "rule del oif eniA lookup 7",
                    "rules",
                ),
                (
                    "-6 rule add iif eniA lookup 7",
                    "-6 rule del iif eniA lookup 7",
                    "rules",
                ),
                // A rule made by an alternative name that is then taken off the device: the kernel
                // keeps it attached by the device's index, and no link holds its name.
                (
                    "link property add dev d0 altname uplink0\nrule add iif uplink0 lookup 7\nlink property del dev d0 altname uplink0",
                    "rule del iif uplink0 lookup 7",
                    "rules",
                ),
                (
                    "link property add dev d0 altname uplink0\nrule add oif uplink0 lookup 7\nlink property del dev d0 altname uplink0",
                    "rule del oif uplink0 lookup 7",
                    "rules",
                ),
            ];
            for (add, remove, detail) in cases {
                ip(add);
                assert_eq!(
                    namespace.capture("d0"),
                    Err(EniError::Unverifiable(detail)),
                    "{add}"
                );
                ip(remove);
                assert!(namespace.capture("d0").is_ok(), "{remove}");
            }
        },
    );
}

/// The IPv6 routes of every table of the child's namespace, as one `ip -j`
/// dump prints them: a route outside the main table holds a `table` member.
fn routes6() -> Vec<Value> {
    dumped(&["-j", "-6", "route", "show", "table", "all"])
}

/// The lines of the kernel's own listing of the routes of every IPv6 table
/// of the calling thread's namespace that are none of the entries the
/// kernel keeps at a table's root. A root's entry is read here in every
/// word but its reference count: the destination `::/0`, no source, no
/// gateway, the metric `ffffffff`, a use count of zero, the flags of a
/// reject route with no next hop and the loopback device.
///
/// # Panics
///
/// `listed_routes6` panics where the listing cannot be read or holds no
/// root's entry.
fn listed_routes6() -> Vec<String> {
    let listing = fs::read_to_string("/proc/thread-self/net/ipv6_route").unwrap();
    let zero = "0".repeat(32);
    let root = |line: &&str| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let [
            destination,
            "00",
            source,
            "00",
            gateway,
            metric,
            _,
            used,
            flags,
            "lo",
        ] = fields[..]
        else {
            return false;
        };
        [destination, source, gateway] == [zero.as_str(); 3]
            && [metric, used, flags] == ["ffffffff", "00000000", "00200200"]
    };
    assert!(
        listing.lines().any(|line| root(&line)),
        "premise: the kernel lists the entry at a table's root: {listing:?}"
    );
    (listing.lines().filter(|line| !root(line)))
        .map(str::to_owned)
        .collect()
}

/// The capture's answers in a namespace that holds no IPv6 address, on a
/// real kernel: the namespace's loopback is down and the ENI's address
/// generation is off. The capture judges the IPv6 listings of such a
/// namespace by the kernel's own listing of its IPv6 routes, and each step
/// holds, beside the capture's answer, what that listing and an
/// independent `ip -j` dump print. The steps start in a namespace with no
/// device but its loopback and leave it so.
///
/// With the ENI down the namespace holds no IPv6 route: the kernel lists
/// the entries at its tables' roots alone, and the capture returns the
/// record. An `unreachable` route then stands in the main table, on the
/// loopback device by the kernel's own choice and with the flags of a
/// root's entry, so no route of the namespace lists a table while the
/// kernel lists a route: the capture refuses with `tables`, where a
/// capture that asked nothing of such listings would return the record.
/// With the ENI up the kernel holds its `multicast ff00::/8` in the local
/// table and the namespace still no address: that route lists its table,
/// so the capture returns a record with the `unreachable` route standing.
/// A route the ENI gains in the main table then refuses with `routes`, and
/// with that route gone, the ENI down and the `unreachable` route removed,
/// the capture returns the first record again.
fn an_ipv6_route_refuses_in_a_namespace_with_no_ipv6_address(namespace: &Namespace) {
    let addresses = || fs::read_to_string("/proc/thread-self/net/if_inet6").unwrap();
    // Whether an `ip -j` dump holds a route to `dst` on `dev` that lists `table`.
    let dumped_as = |dumped: &[Value], dst: &str, dev: &str, table: Option<&str>| {
        dumped.iter().any(|route| {
            ["dst", "dev", "table"].map(|key| route.get(key).and_then(Value::as_str))
                == [Some(dst), Some(dev), table]
        })
    };
    // Whether the kernel's listing holds a route to `route`, its destination and prefix length in
    // the listing's words, that ends in `end`.
    let listed_as = |listed: &[String], route: &str, end: &str| {
        (listed.iter()).any(|line| line.starts_with(route) && line.ends_with(end))
    };
    ip(&format!(
        "link add d0 address {MAC} type dummy
         link set d0 addrgenmode none
         addr add 10.0.1.5/24 dev d0"
    ));
    assert_eq!(
        (addresses(), routes6(), listed_routes6()),
        (String::new(), Vec::new(), Vec::new()),
        "premise: the namespace holds no IPv6 address and no IPv6 route"
    );
    let first = namespace.capture("d0");
    assert!(
        first.is_ok(),
        "beside the entries at the tables' roots alone: {first:?}"
    );
    ip("-6 route add unreachable 2001:db8:9::/64");
    let (dumped, listed) = (routes6(), listed_routes6());
    assert!(
        addresses().is_empty()
            && dumped.len() == 1
            && dumped_as(&dumped, "2001:db8:9::/64", "lo", None),
        "premise: the namespace holds no IPv6 address, and its one IPv6 route lists no table: \
         {dumped:?}"
    );
    assert!(
        listed.len() == 1
            && listed_as(
                &listed,
                "20010db8000900000000000000000000 40 ",
                " 00200200       lo"
            ),
        "premise: the kernel lists that route alone beside its tables' roots, on the loopback \
         device with the flags of a root's entry: {listed:?}"
    );
    assert_eq!(
        namespace.capture("d0"),
        Err(EniError::Unverifiable("tables")),
        "beside a main-table route the kernel lists as {listed:?} and ip as {dumped:?}"
    );
    ip("link set d0 up");
    let (dumped, listed) = (routes6(), listed_routes6());
    assert!(
        addresses().is_empty()
            && dumped_as(&dumped, "ff00::/8", "d0", Some("local"))
            && dumped_as(&dumped, "2001:db8:9::/64", "lo", None),
        "premise: the ENI, up with no IPv6 address, holds the kernel's multicast entry in the \
         local table beside the unreachable route: {dumped:?}"
    );
    assert!(
        listed_as(&listed, "ff000000000000000000000000000000 08 ", " d0"),
        "premise: the kernel lists the ENI's multicast entry: {listed:?}"
    );
    let up = namespace.capture("d0");
    assert!(
        up.as_ref().is_ok_and(|net| net.up),
        "beside a route that lists its table: {up:?}"
    );
    ip("-6 route add 2001:db8:1::/64 dev d0");
    let (dumped, listed) = (routes6(), listed_routes6());
    assert!(
        dumped_as(&dumped, "2001:db8:1::/64", "d0", None)
            && listed_as(&listed, "20010db8000100000000000000000000 40 ", " d0"),
        "premise: the ENI gained a main-table route, which ip dumps as {dumped:?} and the kernel \
         lists as {listed:?}"
    );
    assert_eq!(
        namespace.capture("d0"),
        Err(EniError::Unverifiable("routes")),
        "a main-table route the ENI gained, beside listings of every table"
    );
    ip("-6 route del 2001:db8:1::/64 dev d0
        link set d0 down
        -6 route del unreachable 2001:db8:9::/64");
    assert_eq!(
        (addresses(), routes6(), listed_routes6()),
        (String::new(), Vec::new(), Vec::new()),
        "premise: the namespace holds no IPv6 address and no IPv6 route again"
    );
    assert_eq!(namespace.capture("d0"), first);
    ip("link del d0");
}

/// The kernel's own answers to the lookup of a hop's proxy entry, asked
/// through the system kernel and the binder's `ip` for the device `d0`:
/// an entry of `d0` and an entry of no device each refuse their hop as
/// `Neighbor`, and an entry of `d1` alone leaves its hop without one, as
/// the hop had none ahead of the entries. A run that looks the three up
/// together names the first of them with an entry, behind the hop that has
/// none on `d0`, and a run of the two hops that each have one names the
/// first from its own output. With the two entries gone each hop is shown
/// absent again. Ahead of the entries and behind them one run looks all
/// three hops up and shows each absent, the entry of `d1` standing in the
/// second: this guest's `ip` goes on behind a command that failed and
/// numbers each failure. A device the namespace lacks refuses with
/// `neighbors`. The independent `ip` on `PATH` lists the three entries.
/// This is the one case in which a kernel finds an entry the lookup asks
/// for: the scripted cases state what `ip` prints for one. Its answers are
/// those of the guest's own kernel and `ip`. The case's premise is an
/// `ip` that prints the kernel's message for a request the kernel
/// refuses, which the version line does not show: it reads that message
/// for an ordinary entry that is absent.
#[test]
#[ignore = "needs the disposable QEMU guest namespace campaign with ip, unshare, mount and umount"]
fn a_namespace_finds_a_proxy_entry_by_its_key_or_shows_it_absent() {
    in_namespace(
        "bind::network_tests::a_namespace_finds_a_proxy_entry_by_its_key_or_shows_it_absent",
        |_| {
            let hops = [9, 10, 11].map(|last| Ipv4Addr::new(10, 0, 1, last));
            let [of_device, of_none, of_another] = hops;
            let each = || hops.map(|hop| without_proxy(&SysfsKernel, "d0", &[hop]));
            ip(&format!(
                "link add d0 address {MAC} type dummy
                 link add d1 type dummy
                 link set d0 up
                 link set d1 up"
            ));
            let ordinary = ["-4", "neigh", "get", "10.0.1.9", "dev", "d0"];
            assert_eq!(
                (SysfsKernel.list("ip", &ordinary, "")).map_err(|said| said.to_string()),
                Err("Error: Neighbour entry not found.\n".to_owned()),
                "premise: the guest's ip prints the kernel's message for a request the kernel \
                 refuses; an ip built without libmnl prints none, and no hop is then shown absent"
            );
            assert_eq!(each(), [Ok(()), Ok(()), Ok(())]);
            assert_eq!(without_proxy(&SysfsKernel, "d0", &hops), Ok(()));
            assert_eq!(
                without_proxy(&SysfsKernel, "ks-no-device", &hops),
                Err(EniError::Unverifiable("neighbors"))
            );
            ip("neigh add proxy 10.0.1.9 dev d0
                neigh add proxy 10.0.1.10
                neigh add proxy 10.0.1.11 dev d1");
            let listed = run("ip", &["-4", "neigh", "show", "proxy"]);
            for hop in hops {
                assert!(
                    listed
                        .lines()
                        .any(|line| line.starts_with(&format!("{hop} "))),
                    "premise: the namespace holds a proxy entry of {hop}: {listed}"
                );
            }
            assert_eq!(
                each(),
                [
                    Err(EniError::Neighbor(of_device)),
                    Err(EniError::Neighbor(of_none)),
                    Ok(()),
                ]
            );
            assert_eq!(
                without_proxy(&SysfsKernel, "d0", &[of_another, of_none, of_device]),
                Err(EniError::Neighbor(of_none))
            );
            assert_eq!(
                without_proxy(&SysfsKernel, "d0", &[of_device, of_none]),
                Err(EniError::Neighbor(of_device))
            );
            ip("neigh del proxy 10.0.1.9 dev d0
                neigh del proxy 10.0.1.10");
            assert_eq!(each(), [Ok(()), Ok(()), Ok(())]);
            assert_eq!(without_proxy(&SysfsKernel, "d0", &hops), Ok(()));
        },
    );
}

/// Runs every namespace case of the inventory, each in its own child.
#[test]
#[ignore = "needs the disposable QEMU guest namespace campaign with ip, unshare, mount and umount"]
fn every_namespace_replay_case_is_witnessed() {
    let id = "bind::network_tests::every_namespace_replay_case_is_witnessed";
    if exact_child::is_child(id) {
        exact_child::report(&exact_child::entered(id));
        witness_kind(true);
        exact_child::report(&passed(id));
    } else {
        spawn_namespace(id, every_namespace(), &temp_base());
    }
}
