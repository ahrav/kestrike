//! The network configuration a release replays onto the returned ENI.
//!
//! Release replays the captured MTU, link state, address multiset with
//! broadcast, metric and noprefixroute, and main-table routes in that order
//! onto the returned device, and reads the host's routes between the
//! addresses and the routes.
//!
//! The replay test binds the fixture's ENI alone (no volume) over the fixture host
//! and its fake kernel, releases it, and compares the fake kernel's command
//! log of the release with the configuration the bind captured. It computes
//! what it saw into plain values, lets the binder and the fixture go, and
//! asserts last. The case on a recorded word `ip -batch` cannot pass
//! changes the record between the bind and the release, and judges the
//! release's answer, the record and the command log while its fixture
//! stands.

use super::binder::{BindError, mappings_path};
use super::binder_tests::{bind_eni, new_binder};
use super::eni::NetState;
use super::fake_links::{self, Address, LINKS, VERSION};
use super::fixture::{FakeMetadata, Fixture, ROUTE_READ};

const SHOW_ADDR: &str = "ip -json -details -N addr show dev ens6";

/// What one bind and release showed: the configuration the bind recorded
/// and every command line the fake kernel ran during the release, in order.
struct Seen {
    captured: Option<NetState>,
    bound: Result<(), String>,
    released: Result<(), String>,
    replay: Vec<String>,
}

/// Binds the fixture's ENI alone after `prepare` shaped the fixture and the
/// fake kernel's listings, then releases it, and returns what both showed.
/// Nothing here asserts on the behavior under test.
fn bind_then_release(prepare: impl FnOnce(&Fixture, &super::fixture::FakeKernel)) -> Seen {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    prepare(&fixture, &binder.kernel);
    let bound = bind_eni(&binder, None, &FakeMetadata::new());
    let captured = bound
        .as_ref()
        .ok()
        .and_then(|mappings| mappings.eni.as_ref())
        .map(|binding| binding.net.clone());
    let bound = bound.map(drop).map_err(describe);
    binder.kernel.runs.borrow_mut().clear();
    let released = binder.release(&[]).map_err(describe);
    let replay = binder.kernel.runs.borrow().clone();
    drop(binder);
    drop(fixture);
    Seen {
        captured,
        bound,
        released,
        replay,
    }
}

fn describe(error: BindError) -> String {
    format!("{error:?}")
}

/// Every recorded word is judged before the first command: a record whose
/// address, or whose route, holds a word `ip -batch` cannot pass as itself,
/// here one that opens a comment, fails the `network` step as
/// `InvalidInput` with the record kept and nothing replayed. The read of
/// the tool's version and the link
/// listing are the release's only runs, so no address is assigned ahead of a
/// route the batch could not carry.
#[test]
fn a_recorded_word_ip_batch_cannot_pass_fails_the_network_step_with_nothing_replayed() {
    type Plant = fn(&mut NetState);
    let plants: [(&str, Plant); 2] = [
        ("address", |net| {
            net.addresses.push("10.0.1.7/24 #x".into());
        }),
        ("route", |net| {
            net.routes.push("10.8.0.0/16 via 10.0.1.1 #x".into());
        }),
    ];
    for (kind, plant) in plants {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        let mut mappings =
            bind_eni(&binder, None, &FakeMetadata::new()).expect("premise: the bind succeeds");
        plant(&mut mappings.eni.as_mut().expect("the ENI's binding").net);
        let record = mappings_path(&fixture.state_dir());
        mappings
            .write(&record)
            .expect("premise: the record takes the word");
        let written = std::fs::read(&record).expect("premise: the record stands");
        binder.kernel.runs.borrow_mut().clear();
        let released = binder.release(&[]).map_err(describe);
        let runs = binder.kernel.runs.borrow().clone();
        let refused = released.as_ref().is_err_and(|error| {
            error.contains("step: \"network\"") && error.contains("InvalidInput")
        });
        let kept = std::fs::read(&record).is_ok_and(|kept| kept == written);
        assert_eq!(
            (refused, kept, runs),
            (true, true, vec![VERSION.to_owned(), LINKS.to_owned()]),
            "a recorded {kind} word, (refused, the record kept byte for byte, the runs): {released:?}"
        );
    }
}

/// The replay is the record's, not a fixed text: for a link that was down
/// and three addresses, all three with broadcast address 10.0.1.255, release
/// runs one `addr replace` per recorded address whose words between
/// `replace` and `dev` are the recorded entry, after the MTU and the `down`
/// link command and before the route read, which the recorded routes follow.
#[test]
fn release_replays_the_recorded_multiset_after_a_down_link() {
    let seen = bind_then_release(|fixture, kernel| {
        fixture.file("sys/class/net/ens6/flags", "0x1002\n");
        let later = |local: &str| {
            Address::inet(local, 24, "ens6")
                .broadcast("10.0.1.255")
                .flag("secondary")
                .flag("noprefixroute")
        };
        kernel.outputs.borrow_mut().insert(
            SHOW_ADDR.into(),
            Some(fake_links::addressed(
                &fake_links::ens6(),
                &[
                    fake_links::ens6_address(),
                    later("10.0.1.6"),
                    later("10.0.1.7").metric(77),
                ],
            )),
        );
    });

    assert_eq!(seen.bound, Ok(()), "premise: the ENI-only bind succeeds");
    let captured = seen
        .captured
        .expect("premise: the bind records the ENI's configuration");
    assert!(!captured.up, "premise: the bind captured the link as down");
    assert_eq!(
        captured.addresses.len(),
        3,
        "premise: the bind captured three addresses"
    );
    assert!(
        captured
            .addresses
            .iter()
            .all(|address| address.contains(" brd 10.0.1.255"))
            && captured
                .addresses
                .iter()
                .any(|address| address.contains(" metric 1003"))
            && captured
                .addresses
                .iter()
                .any(|address| address.ends_with(" metric 77 noprefixroute")),
        "premise: the captured addresses carry a broadcast address, a metric and noprefixroute: {:?}",
        captured.addresses
    );
    assert_eq!(seen.released, Ok(()), "release succeeds");

    let mut expected = vec![
        VERSION.to_owned(),
        LINKS.to_owned(),
        format!("ip link set dev if6 mtu {}", captured.mtu),
        "ip link set dev if6 down".to_owned(),
    ];
    expected.extend(
        captured
            .addresses
            .iter()
            .map(|address| format!("ip addr replace {address} dev if6")),
    );
    let addresses_end = expected.len();
    assert!(
        seen.replay.len() >= addresses_end + ROUTE_READ.len(),
        "release runs the MTU, link and address commands and the route read: {:?}",
        seen.replay
    );
    assert_eq!(
        seen.replay[..addresses_end],
        expected[..],
        "release replays the MTU, the down link and every recorded address with its attributes, in that order"
    );
    let routes_start = addresses_end + ROUTE_READ.len();
    assert_eq!(
        seen.replay[addresses_end..routes_start],
        ROUTE_READ,
        "release reads the host's routes behind the addresses"
    );
    let mut routes: Vec<String> = seen.replay[routes_start..]
        .iter()
        .map(|line| {
            line.strip_prefix("ip route replace ")
                .and_then(|route| route.strip_suffix(" dev if6"))
                .unwrap_or(line)
                .to_owned()
        })
        .collect();
    let mut recorded = captured.routes.clone();
    routes.sort();
    recorded.sort();
    assert_eq!(
        routes, recorded,
        "after the route read release replays the recorded routes and nothing else"
    );
}

/// The replay control counts every `ip` line of a restore as a step of the
/// binder model except the listings a restore is known to read: the read
/// of the tool's version, the link
/// listing ahead of the first command and the three lines of the route
/// read. A command that writes is a step whatever word it carries, as a
/// route whose protocol the host names `show` carries that word, and so is
/// a listing no restore is known to read, as the link listing in lines
/// is, which the replay's supervisor
/// then refuses.
#[test]
fn the_replay_control_passes_over_listings_alone_and_counts_every_write_as_a_step() {
    use super::replay_control::{lists, network_phase};
    let listings = [VERSION, LINKS].into_iter().chain(ROUTE_READ);
    for listing in listings {
        assert!(lists(listing), "{listing}");
        for mode in ["release", "rollback"] {
            assert_eq!(network_phase(mode, listing), None, "{mode}: {listing}");
        }
    }
    for step in [
        "ip link set dev if6 mtu 9001",
        "ip addr replace 10.0.1.5/24 brd 10.0.1.255 dev if6",
        "ip route replace 10.0.2.0/24 proto show scope link dev if6",
        "ip route append 10.0.2.0/24 proto show scope link dev if6",
        "ip route replace show dev if6",
        "ip -o link show",
        "ip -4 -o addr show dev if6",
        "ip -4 -o rule show",
        "ip -6 -o route show table all",
    ] {
        assert!(!lists(step), "{step}");
        assert_eq!(
            ["release", "rollback", "bind"].map(|mode| network_phase(mode, step)),
            [Some("networkBatch"), Some("rollbackNetworkBatch"), None],
            "{step}"
        );
    }
    assert!(!lists("show ip route"), "a line of another program");
}
