//! The device release restores an ENI's network state onto, and how long
//! release looks for it.
//!
//! Each test binds the fixture's ENI alone, shapes the host's network devices
//! and the fake kernel's settle queue and command outcomes, runs
//! `Binder::release`, and reads what release did from the fake kernel's
//! virtual clock, settle queue and command log. A test decides its verdict
//! into plain values while the fixture lives, drops the fixture, then asserts.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::time::Duration;

use super::binder::{BindError, Binder, mappings_path};
use super::binder_tests::{bind_eni, new_binder};
use super::fake_links;
use super::fixture::{ENI_BDF, ENI_MAC, FakeKernel, FakeMetadata, Fixture, ROUTE_READ};
use super::host::Kernel;
use super::replay_control::lists;

/// The wait between two lookup probes, and between a failed replay and its second lookup.
const INTERVAL: Duration = Duration::from_millis(100);
/// The first command of every restore of the fixture's ENI.
pub(super) const MTU: &str = "ip link set dev if6 mtu 9001";
/// The link listing that precedes every replay's commands; it names no device and writes none.
const LISTING: &str = fake_links::LINKS;
/// The read of the tool's version, the first run of every release that reaches the restore of an ENI.
const VERSION: &str = fake_links::VERSION;

/// What one release did, in plain values.
#[derive(Debug, PartialEq)]
pub(super) struct Seen {
    /// `ok`, `network` for `BindError::Network`, `step:<name>` for `BindError::Step`, else `other`.
    pub(super) ended: String,
    /// Settling intervals release waited through, on the fake kernel's virtual clock; `u32::MAX` when
    /// the wait is not a whole number of intervals.
    waits: u32,
    /// Queued settle actions release left unrun.
    settles_left: usize,
    /// Every command release ran, in order.
    pub(super) runs: Vec<String>,
    /// Whether the binding record is still in the state directory, byte for byte as it stood ahead of
    /// the release.
    pub(super) record_kept: bool,
}

/// A fixture host whose ENI is bound alone, with an empty command log.
pub(super) fn bound() -> (Fixture, Binder<FakeKernel>) {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    bind_eni(&binder, None, &FakeMetadata::new()).expect("premise: the ENI-only bind succeeds");
    binder.kernel.runs.borrow_mut().clear();
    (fixture, binder)
}

/// The count of intervals in `waited` when it is exactly that many intervals long, else `u32::MAX`,
/// which no test expects: a wait of any other length matches no count.
fn whole_intervals(waited: Duration) -> u32 {
    let count = u32::try_from(waited.as_nanos() / INTERVAL.as_nanos()).unwrap_or(u32::MAX);
    if INTERVAL.checked_mul(count) == Some(waited) {
        count
    } else {
        u32::MAX
    }
}

/// Runs release and records what it did. It asserts nothing.
pub(super) fn release(fixture: &Fixture, binder: &Binder<FakeKernel>) -> Seen {
    let before = fs::read(mappings_path(&fixture.state_dir())).ok();
    let started = binder.kernel.now();
    let ended = match binder.release(&[]) {
        Ok(_) => "ok".to_owned(),
        Err(BindError::Network(_)) => "network".to_owned(),
        Err(BindError::Step { step, .. }) => format!("step:{step}"),
        Err(_) => "other".to_owned(),
    };
    let waited = binder.kernel.now() - started;
    Seen {
        ended,
        waits: whole_intervals(waited),
        settles_left: binder.kernel.on_settle.borrow().len(),
        runs: binder.kernel.runs.borrow().clone(),
        record_kept: before.is_some()
            && fs::read(mappings_path(&fixture.state_dir())).ok() == before,
    }
}

/// The directory of network device `name` in the fixture's sysfs.
fn net(fixture: &Fixture, name: &str) -> PathBuf {
    fixture.root.join("sys/class/net").join(name)
}

/// Adds a second device `name` that carries the ENI's MAC on the ENI's own PCI function.
fn duplicate_on_the_recorded_function(fixture: &Fixture, name: &str) {
    fixture.file(
        &format!("sys/class/net/{name}/address"),
        &format!("{ENI_MAC}\n"),
    );
    fixture.file(&format!("sys/class/net/{name}/flags"), "0x1003\n");
    fixture.file(&format!("sys/class/net/{name}/mtu"), "9001\n");
    symlink(fixture.host.pci(ENI_BDF), net(fixture, name).join("device")).unwrap();
}

/// Moves the ENI's device out of sysfs and queues `waits` settle actions, the last of which moves
/// it back, so the device is there again at lookup probe `waits + 1`.
fn returning_after(fixture: &Fixture, binder: &Binder<FakeKernel>, waits: usize) {
    let (home, away) = (net(fixture, "ens6"), fixture.root.join("ens6-away"));
    fs::rename(&home, &away).unwrap();
    let mut settles = binder.kernel.on_settle.borrow_mut();
    settles.extend((1..waits).map(|_| Box::new(|| {}) as Box<dyn FnOnce()>));
    settles.push(Box::new(move || fs::rename(&away, &home).unwrap()));
}

/// Whether every command but the listings of the host's links and routes names the ENI by its
/// interface index, the whole word behind `dev`, and one of them writes: a log of listings alone,
/// the route read's listing by device among them, restores nothing. The listings that name no device
/// are the read of the tool's version, the link listing ahead of a replay's commands and the last
/// two of the route read.
pub(super) fn targets_only_if6(runs: &[String]) -> bool {
    let on_if6 = |run: &String| {
        let mut words = run.split_whitespace().skip_while(|word| *word != "dev");
        words.nth(1) == Some("if6")
    };
    let of_the_host = |run: &String| {
        *run == VERSION || *run == LISTING || ROUTE_READ[1..].contains(&run.as_str())
    };
    // The replay control's rule tells a listing a restore reads from every other run, which writes or
    // is a listing no restore is known to read.
    let writes = |run: &String| !lists(run);
    runs.iter().any(writes) && runs.iter().filter(|run| !of_the_host(run)).all(on_if6)
}

/// Two devices carry the recorded MAC on the recorded function, so no device is the
/// unique target: release probes 50 times across 49 waits, runs no command, fails as `Network` and
/// keeps the record. Replaying the network state onto either device would configure a device the
/// record does not identify.
#[test]
fn two_devices_with_the_recorded_mac_on_the_recorded_function_are_never_targeted() {
    let (fixture, binder) = bound();
    duplicate_on_the_recorded_function(&fixture, "eth9");
    let seen = release(&fixture, &binder);
    drop(binder);
    drop(fixture);
    assert_eq!(
        seen,
        Seen {
            ended: "network".into(),
            waits: 49,
            settles_left: 0,
            runs: vec![VERSION.into()],
            record_kept: true,
        },
        "an ambiguous match is no target"
    );
}

/// The sibling: the same bind and release with the one recorded device alone. The first probe finds
/// it, so release waits through no interval, writes only to that device and removes the record.
#[test]
fn the_one_device_with_the_recorded_mac_on_the_recorded_function_is_restored_at_once() {
    let (fixture, binder) = bound();
    let seen = release(&fixture, &binder);
    drop(binder);
    drop(fixture);
    assert_eq!(
        (seen.ended.as_str(), seen.waits, seen.record_kept),
        ("ok", 0, false),
        "{seen:?}"
    );
    assert!(targets_only_if6(&seen.runs), "{:?}", seen.runs);
}

/// Uniqueness is judged at every probe: while a second same-MAC device sits on the recorded
/// function release only waits, and the probe after that device leaves finds the one target. With
/// the duplicate gone at the third wait, release restores after exactly three waits.
#[test]
fn a_lookup_waits_while_the_match_is_ambiguous_and_targets_the_device_once_it_is_unique() {
    let (fixture, binder) = bound();
    duplicate_on_the_recorded_function(&fixture, "eth9");
    let extra = net(&fixture, "eth9");
    binder.kernel.on_settle.borrow_mut().extend([
        Box::new(|| {}) as Box<dyn FnOnce()>,
        Box::new(|| {}),
        Box::new(move || fs::remove_dir_all(&extra).unwrap()),
    ]);
    let seen = release(&fixture, &binder);
    drop(binder);
    drop(fixture);
    assert_eq!(
        (
            seen.ended.as_str(),
            seen.waits,
            seen.settles_left,
            seen.record_kept
        ),
        ("ok", 3, 0, false),
        "{seen:?}"
    );
    assert!(targets_only_if6(&seen.runs), "{:?}", seen.runs);
}

/// A device that carries the recorded MAC on another function lies outside the match. Alone, it
/// leaves release with no target: 49 waits, no command, `Network`, the record kept. Beside the
/// recorded function's device, which returns at the first wait, it receives no command.
#[test]
fn a_same_mac_device_on_another_function_is_never_targeted() {
    let (fixture, binder) = bound();
    fs::rename(net(&fixture, "ens6"), fixture.root.join("ens6-away")).unwrap();
    fixture.netdev("bond0", "0000:00:09.0", ENI_MAC, 0x1003);
    let alone = release(&fixture, &binder);
    drop(binder);
    drop(fixture);

    let (fixture, binder) = bound();
    returning_after(&fixture, &binder, 1);
    fixture.netdev("bond0", "0000:00:09.0", ENI_MAC, 0x1003);
    let beside = release(&fixture, &binder);
    drop(binder);
    drop(fixture);

    assert_eq!(
        alone,
        Seen {
            ended: "network".into(),
            waits: 49,
            settles_left: 0,
            runs: vec![VERSION.into()],
            record_kept: true,
        },
        "another function's device is no target"
    );
    assert_eq!(
        (beside.ended.as_str(), beside.waits, beside.record_kept),
        ("ok", 1, false),
        "{beside:?}"
    );
    assert!(targets_only_if6(&beside.runs), "{:?}", beside.runs);
}

/// One lookup makes at most 50 probes and 49 waits. A device back at the 49th wait is found by the
/// 50th probe and restored. A device that would come back at the 50th wait is never seen: release
/// fails as `Network` after exactly 49 waits, leaves the 50th settle action queued, runs no command
/// and keeps the record.
#[test]
fn a_lookup_makes_at_most_fifty_probes_and_forty_nine_waits() {
    let (fixture, binder) = bound();
    returning_after(&fixture, &binder, 49);
    let found = release(&fixture, &binder);
    drop(binder);
    drop(fixture);

    let (fixture, binder) = bound();
    returning_after(&fixture, &binder, 50);
    let missed = release(&fixture, &binder);
    drop(binder);
    drop(fixture);

    assert_eq!(
        (
            found.ended.as_str(),
            found.waits,
            found.settles_left,
            found.record_kept
        ),
        ("ok", 49, 0, false),
        "{found:?}"
    );
    assert!(targets_only_if6(&found.runs), "{:?}", found.runs);
    assert_eq!(
        missed,
        Seen {
            ended: "network".into(),
            waits: 49,
            settles_left: 1,
            runs: vec![VERSION.into()],
            record_kept: true,
        },
        "the 50th probe is the last"
    );
}

/// One restore runs at most 51 replays. Every replay fails at its first command and every interval
/// renames the device, so each failure is followed by one wait and a rerun under the new name; the
/// 51st failure, after the 50th rename, is returned as the network step's error with the record
/// kept. Each replay is a link listing and the refused command on the interface index.
#[test]
fn a_restore_runs_at_most_fifty_one_batches_across_renames() {
    let (fixture, binder) = bound();
    binder.kernel.outputs.borrow_mut().insert(MTU.into(), None);
    let names = ["ens6", "eth0"];
    let renames = (0..60).map(|turn| {
        let (from, to) = (
            net(&fixture, names[turn % 2]),
            net(&fixture, names[(turn + 1) % 2]),
        );
        Box::new(move || fs::rename(&from, &to).unwrap()) as Box<dyn FnOnce()>
    });
    binder.kernel.on_settle.borrow_mut().extend(renames);
    let seen = release(&fixture, &binder);
    drop(binder);
    drop(fixture);

    let batches = seen.runs.iter().filter(|run| *run == MTU).count();
    let shaped = seen.runs.first().is_some_and(|run| run == VERSION)
        && seen.runs[1..]
            .chunks(2)
            .all(|batch| batch == [LISTING, MTU]);
    assert_eq!(
        (
            seen.ended.as_str(),
            batches,
            seen.waits,
            seen.settles_left,
            seen.record_kept
        ),
        ("step:network", 51, 51, 60 - 51, true),
        "{seen:?}"
    );
    assert!(
        shaped,
        "the release reads the tool's version once, and each batch lists the links and stops at its \
         first command: {:?}",
        seen.runs
    );
}

/// One restore runs at most 102 write batches, two for each of its 51 replays. Every replay passes
/// its batch of the MTU, the link state and the addresses and its route read and is refused its
/// route command, and every interval renames the device. Each replay is then five `ip` processes:
/// the link listing, the batch ahead of the route read, the read's route listings, its link
/// listing, and the batch of the routes. No
/// word of the fixture's record makes a batch run as several processes, so each write batch is one
/// process here, and the count of processes that write is the count of write batches. The
/// 51st failure, after the 50th rename, is returned as the network step's error with the record
/// kept.
#[test]
fn a_restore_runs_at_most_two_write_batches_a_replay_and_one_hundred_and_two_across_renames() {
    const ROUTE: &str =
        "ip route replace 10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003 dev if6";
    let (fixture, binder) = bound();
    binder.kernel.processes.borrow_mut().clear();
    (binder.kernel.outputs.borrow_mut()).insert(ROUTE.into(), None);
    let names = ["ens6", "eth0"];
    let renames = (0..60).map(|turn| {
        let (from, to) = (
            net(&fixture, names[turn % 2]),
            net(&fixture, names[(turn + 1) % 2]),
        );
        Box::new(move || fs::rename(&from, &to).unwrap()) as Box<dyn FnOnce()>
    });
    binder.kernel.on_settle.borrow_mut().extend(renames);
    let seen = release(&fixture, &binder);
    let starts = binder.kernel.processes.borrow().clone();
    drop(binder);
    drop(fixture);

    // The first command each `ip` process of the release read.
    let first: Vec<&str> = (starts.iter())
        .map(|start| seen.runs[*start].as_str())
        .collect();
    let replays = first.iter().filter(|run| **run == MTU).count();
    let write_batches = first.iter().filter(|run| !lists(run)).count();
    assert_eq!(
        (
            seen.ended.as_str(),
            replays,
            write_batches,
            first.len(),
            seen.waits,
            seen.settles_left,
            seen.record_kept
        ),
        ("step:network", 51, 102, 256, 51, 60 - 51, true),
        "{seen:?}"
    );
    assert!(
        first[0] == VERSION
            && (first[1..].chunks(5))
                .all(|replay| replay == [LISTING, MTU, ROUTE_READ[0], LISTING, ROUTE]),
        "the release reads the tool's version once, and each replay lists the links, writes its \
         first batch, reads the routes, lists the links again and is refused its route: {first:?}"
    );
}

/// A failed replay reruns only under a newly resolved name. A rename that lands while the replay
/// fails is seen by the lookup right after it, so the rerun follows with no wait. A rename that
/// lands during the next interval is seen by the second lookup, so the rerun follows one wait. In
/// both the first replay stops at its refused command and the rerun completes on the same index.
#[test]
fn a_failed_batch_reruns_under_a_new_name_found_at_once_or_after_one_interval() {
    let renamed_before_release = |binder: &Binder<FakeKernel>, fixture: &Fixture| {
        let (named, enumerated) = (net(fixture, "ens6"), net(fixture, "eth0"));
        fs::rename(&named, &enumerated).unwrap();
        binder
            .kernel
            .queued
            .borrow_mut()
            .insert(MTU.into(), [None].into());
        (enumerated, named)
    };

    let (fixture, binder) = bound();
    let (from, to) = renamed_before_release(&binder, &fixture);
    binder.kernel.during_run.replace(Some((
        MTU.into(),
        Box::new(move || fs::rename(&from, &to).unwrap()),
    )));
    let at_once = release(&fixture, &binder);
    drop(binder);
    drop(fixture);

    let (fixture, binder) = bound();
    let (from, to) = renamed_before_release(&binder, &fixture);
    binder
        .kernel
        .on_settle
        .borrow_mut()
        .push(Box::new(move || fs::rename(&from, &to).unwrap()));
    let after_one = release(&fixture, &binder);
    drop(binder);
    drop(fixture);

    for (seen, waits) in [(&at_once, 0), (&after_one, 1)] {
        assert_eq!(
            (
                seen.ended.as_str(),
                seen.waits,
                seen.settles_left,
                seen.record_kept
            ),
            ("ok", waits, 0, false),
            "{seen:?}"
        );
        assert_eq!(
            seen.runs.iter().filter(|run| *run == MTU).count(),
            2,
            "{:?}",
            seen.runs
        );
        assert_eq!(
            seen.runs[..4],
            [VERSION, LISTING, MTU, LISTING],
            "{:?}",
            seen.runs
        );
        assert!(
            seen.runs.iter().any(|run| run == "ip link set dev if6 up"),
            "{:?}",
            seen.runs
        );
        assert!(targets_only_if6(&seen.runs), "{:?}", seen.runs);
    }
}

/// A replay that fails under a name the device keeps through one interval is not rerun: release
/// returns that replay's error as the network step's after exactly one wait, and keeps the record.
#[test]
fn a_failed_batch_under_an_unchanged_name_returns_its_error() {
    let (fixture, binder) = bound();
    binder
        .kernel
        .queued
        .borrow_mut()
        .insert(MTU.into(), [None].into());
    let seen = release(&fixture, &binder);
    drop(binder);
    drop(fixture);
    assert_eq!(
        seen,
        Seen {
            ended: "step:network".into(),
            waits: 1,
            settles_left: 0,
            runs: vec![VERSION.into(), LISTING.into(), MTU.into()],
            record_kept: true,
        },
        "no rerun under an unchanged name"
    );
}

/// Each restore sets the MTU, then the link state, then the recorded addresses in the recorded
/// order, reads the host's routes, then writes the recorded routes: host-scope routes, then
/// link-scope and other gateway-less routes, then the rest. The recorded host-scope route of the
/// local table is the kernel's own and is not replayed. Every command that writes, and the route
/// read's listing by device, names the interface index, after the link listing. The
/// record the restore replays holds the MTU, the link state, each address with its broadcast
/// address, metric and `noprefixroute`, and the main-table routes alone, and the device release
/// restores holds interface index 6.
#[test]
fn each_restore_batch_orders_the_mtu_link_addresses_and_routes() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let mut outputs = binder.kernel.outputs.borrow_mut();
    outputs.insert(
        fake_links::address_listing("ens6"),
        Some(fake_links::addressed(
            &fake_links::ens6(),
            &[
                fake_links::ens6_address(),
                fake_links::Address::inet("10.0.1.6", 24, "ens6")
                    .broadcast("10.0.1.255")
                    .flag("secondary")
                    .flag("noprefixroute"),
            ],
        )),
    );
    outputs.insert(
        "ip -4 -o route show table all dev ens6".into(),
        Some(
            "10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003\n10.9.0.0/16 via 10.0.1.1 metric 50\n\
             local 10.0.1.5 table local proto kernel scope host src 10.0.1.5\n"
                .into(),
        ),
    );
    drop(outputs);
    super::fake_routes4::list(&binder.kernel);
    let mappings =
        bind_eni(&binder, None, &FakeMetadata::new()).expect("premise: the ENI-only bind succeeds");
    let net = mappings.eni.map(|eni| eni.net);
    binder.kernel.runs.borrow_mut().clear();
    let seen = release(&fixture, &binder);
    let index = fixture.host.netdev_index_on("ens6", ENI_BDF);
    drop(binder);
    drop(fixture);
    let net = net.expect("the bind records the ENI's configuration");
    assert_eq!((net.mtu.get(), net.up), (9001, true));
    assert_eq!(
        net.addresses,
        [
            "10.0.1.5/24 brd 10.0.1.255 metric 1003",
            "10.0.1.6/24 brd 10.0.1.255 noprefixroute",
        ]
    );
    assert_eq!(
        net.routes,
        [
            "10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003",
            "10.9.0.0/16 via 10.0.1.1 metric 50",
        ]
    );
    assert_eq!(
        index,
        Some(6),
        "the returned device holds interface index 6"
    );
    assert_eq!(
        (seen.ended.as_str(), seen.waits, seen.record_kept),
        ("ok", 0, false),
        "{seen:?}"
    );
    assert_eq!(
        seen.runs,
        [
            VERSION,
            LISTING,
            MTU,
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

/// `waits` counts whole intervals alone: a wait one nanosecond longer or shorter than 49 intervals, or
/// of 49 intervals of 101 ms, is no count a test expects.
#[test]
fn a_wait_that_is_no_whole_number_of_intervals_matches_no_count() {
    let nanosecond = Duration::from_nanos(1);
    assert_eq!(whole_intervals(Duration::ZERO), 0);
    assert_eq!(whole_intervals(INTERVAL * 49), 49);
    assert_eq!(whole_intervals(INTERVAL * 49 + nanosecond), u32::MAX);
    assert_eq!(whole_intervals(INTERVAL * 49 - nanosecond), u32::MAX);
    assert_eq!(whole_intervals(Duration::from_millis(101) * 49), u32::MAX);
}

/// The control for the first clause of `targets_only_if6`: a log of listings alone holds no command
/// that writes to the ENI, so it does not count as targeting it, whether or not it holds the route
/// read's listing by the ENI's index.
#[test]
fn a_log_without_a_command_targets_no_device() {
    assert!(targets_only_if6(&[LISTING.to_owned(), MTU.to_owned()]));
    assert!(!targets_only_if6(&[LISTING.to_owned()]));
    assert!(!targets_only_if6(&[
        LISTING.to_owned(),
        ROUTE_READ[1].to_owned(),
        ROUTE_READ[2].to_owned()
    ]));
    let read_only: Vec<String> = std::iter::once(LISTING)
        .chain(ROUTE_READ)
        .map(str::to_owned)
        .collect();
    assert!(!targets_only_if6(&read_only), "{read_only:?}");
    assert!(!targets_only_if6(&[]));
}

/// The control for the second clause of `targets_only_if6`: one command on another interface index
/// beside the ENI's own commands is a command on another device, and so is one on an index whose
/// name only starts with `if6`, and so is the route read's listing by device on another index.
#[test]
fn a_log_with_a_command_on_another_index_does_not_target_if6_alone() {
    for other in [
        "ip link set dev if7 up",
        "ip link set dev if60 up",
        "ip -4 -o route show table all dev if7",
    ] {
        assert!(
            !targets_only_if6(&[LISTING.to_owned(), MTU.to_owned(), other.to_owned()]),
            "{other}"
        );
    }
}
