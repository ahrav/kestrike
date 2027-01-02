//! The ENI readers read the calling thread's network tables under
//! `proc/thread-self/net`.

use std::fs;
use std::net::Ipv4Addr;
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::Path;
use std::thread;
use std::time::Duration;

use super::binder::{BindError, Binder, mappings_path};
use super::binder_tests::{ALLOWLISTED, bind_eni, bind_volume, new_binder, observed};
use super::eni::EniError;
use super::fixture::{
    Action, BDF, ENI, ENI_BDF, FakeKernel, FakeMetadata, Fixture, NET_DEV_HEADER, VOLUME,
    mountinfo, watched,
};
use super::host::Host;
use super::identity::PLANTED_BASE;
use super::identity_tests::{RESPELLED_PROC, RESPELLED_ROOT, RESPELLED_SYS, respelled};
use crate::exact_child;

const CHILD_DEADLINE: Duration = Duration::from_secs(60);
const NO_USER_NAMESPACE: i32 = 3;
const NO_ID_MAP: i32 = 4;
const NO_NETWORK_NAMESPACE: i32 = 5;
const SHARED_REFUSED: i32 = 6;
const SPLIT_ADMITTED: i32 = 7;
const SHARED_THREAD_REFUSED: i32 = 8;
const NO_SPLIT: i32 = 9;

/// Separate copies let tests change a table in one proc view while
/// preserving its contents in the other.
fn split() -> Fixture {
    let fixture = Fixture::new(512);
    let proc = &fixture.host.proc;
    fs::remove_file(proc.join("thread-self")).unwrap();
    for table in ["mountinfo", "net/dev", "net/route", "net/rt6_stats"] {
        let thread = proc.join("thread-self").join(table);
        fs::create_dir_all(thread.parent().unwrap()).unwrap();
        fs::copy(proc.join("self").join(table), thread).unwrap();
    }
    fs::create_dir_all(proc.join("thread-self/ns")).unwrap();
    fs::hard_link(proc.join("self/ns/net"), proc.join("thread-self/ns/net")).unwrap();
    fixture
}

fn resolved(fixture: &Fixture) -> Result<(), EniError> {
    (fixture.host)
        .resolve_eni(&FakeMetadata::new(), ENI)
        .map(drop)
}

fn default_route() -> String {
    let zero = "0".repeat(32);
    format!("{zero} 00 {zero} 00 {zero} 00000400 00000001 00000000 00000003     ens6\n")
}

#[test]
fn the_device_listing_is_the_thread_s() {
    let thread = split();
    thread.file("proc/thread-self/net/dev", NET_DEV_HEADER);
    assert_eq!(
        resolved(&thread),
        Err(EniError::Unverifiable("route")),
        "the thread's listing lacks the device the leader's lists"
    );
    let leader = split();
    leader.file("proc/self/net/dev", NET_DEV_HEADER);
    assert_eq!(
        resolved(&leader),
        Ok(()),
        "the leader's listing lacks the device the thread's lists"
    );
}

#[test]
fn the_ipv6_route_table_is_the_thread_s() {
    let thread = split();
    thread.file("proc/thread-self/net/ipv6_route", &default_route());
    assert_eq!(
        resolved(&thread),
        Err(EniError::Management),
        "an IPv6 default route in the thread's view alone"
    );
    let leader = split();
    leader.file("proc/self/net/ipv6_route", &default_route());
    assert_eq!(
        resolved(&leader),
        Ok(()),
        "an IPv6 default route in the leader's view alone"
    );
}

#[test]
fn the_route_census_is_the_thread_s() {
    let thread = split();
    thread.file("proc/thread-self/net/ipv6_route", "");
    assert_eq!(
        resolved(&thread),
        Ok(()),
        "premise: an empty IPv6 route table under the thread's census"
    );
    fs::remove_file(thread.host.proc.join("thread-self/net/rt6_stats")).unwrap();
    assert_eq!(
        resolved(&thread),
        Err(EniError::Unverifiable("ipv6_route")),
        "the thread's census missing beside the leader's"
    );
    let leader = split();
    leader.file("proc/thread-self/net/ipv6_route", "");
    fs::remove_file(leader.host.proc.join("self/net/rt6_stats")).unwrap();
    assert_eq!(
        resolved(&leader),
        Ok(()),
        "the leader's census missing beside the thread's"
    );
}

fn ipv6_reads(fixture: &Fixture) -> Vec<String> {
    let kernel = FakeKernel::new(&fixture.host);
    assert!(
        fixture.host.net_state(&kernel, "ens6").is_ok(),
        "premise: the capture admits the device"
    );
    let runs = kernel.runs.borrow();
    let ipv6 = runs.iter().filter(|run| run.starts_with("ip -6"));
    ipv6.cloned().collect()
}

#[test]
fn the_ipv6_address_table_is_probed_and_read_in_the_thread_s_view() {
    const LOCAL: &str = "00000000000000000000000000000001 01 80 10 80       lo\n";
    const GLOBAL: &str = "26001f18000000000000000000000005 03 80 00 80     ens6\n";
    let no_command: [&str; 0] = [];
    let thread = split();
    thread.file("proc/thread-self/net/if_inet6", LOCAL);
    assert_ne!(
        ipv6_reads(&thread),
        no_command,
        "the table present in the thread's view alone: the IPv6 reads run"
    );
    let leader = split();
    leader.file("proc/self/net/if_inet6", LOCAL);
    assert_eq!(
        ipv6_reads(&leader),
        no_command,
        "the table present in the leader's view alone: the IPv6 program runs no command"
    );
    let kernel = FakeKernel::new(&thread.host);
    thread.file("proc/thread-self/net/if_inet6", GLOBAL);
    assert_eq!(
        thread.host.net_state(&kernel, "ens6").map(drop),
        Err(EniError::Unverifiable("ipv6")),
        "a global address on the device in the thread's table"
    );
    leader.file("proc/self/net/if_inet6", GLOBAL);
    assert_eq!(
        ipv6_reads(&leader),
        no_command,
        "the same address in the leader's table alone"
    );
}

#[test]
fn a_missing_thread_network_directory_refuses() {
    let fixture = split();
    fs::remove_dir_all(fixture.host.proc.join("thread-self/net")).unwrap();
    assert!(
        fixture.host.proc.join("self/net/dev").exists(),
        "premise: the leader's network directory stands"
    );
    let kernel = FakeKernel::new(&fixture.host);
    assert_eq!(
        fixture.host.net_state(&kernel, "ens6").map(drop),
        Err(EniError::Unverifiable("addresses")),
        "the capture, with no network directory for the thread"
    );
    assert_eq!(
        resolved(&fixture),
        Err(EniError::Unverifiable("route")),
        "the resolution, with no network directory for the thread"
    );
}

#[test]
fn a_thread_in_another_network_namespace_than_its_leader_refuses() {
    let fixture = split();
    assert_eq!(
        resolved(&fixture),
        Ok(()),
        "premise: the thread and the leader name one network namespace"
    );
    in_another_namespace(&fixture);
    assert_eq!(
        resolved(&fixture),
        Err(EniError::Unverifiable("route")),
        "sysfs and the thread's tables each list a device named ens6, in two namespaces"
    );
    fs::remove_file(fixture.host.proc.join("thread-self/ns/net")).unwrap();
    assert_eq!(
        resolved(&fixture),
        Err(EniError::Unverifiable("route")),
        "the thread's namespace file is absent"
    );
}

/// Gives the thread a namespace file of another inode than the leader's.
fn in_another_namespace(fixture: &Fixture) {
    let own = fixture.host.proc.join("thread-self/ns/net");
    fixture.file("proc/thread-self/ns/other", "");
    fs::rename(fixture.host.proc.join("thread-self/ns/other"), own).unwrap();
}

#[test]
fn a_thread_in_another_namespace_is_refused_whichever_view_holds_the_default_route() {
    const DEFAULT: &str = "Iface\tDestination\tGateway\tFlags\nens6\t00000000\t0101000A\t0003\n";
    let resolve = |other: bool, leader_default: bool, thread_default: bool| {
        let fixture = split();
        if leader_default {
            fixture.file("proc/self/net/route", DEFAULT);
        }
        if thread_default {
            fixture.file("proc/thread-self/net/route", DEFAULT);
        }
        if other {
            in_another_namespace(&fixture);
        }
        resolved(&fixture)
    };
    assert_eq!(
        resolve(false, true, false),
        Ok(()),
        "one namespace, a default route in the leader's table alone"
    );
    assert_eq!(
        resolve(false, false, true),
        Err(EniError::Management),
        "one namespace, a default route in the thread's table"
    );
    assert_eq!(
        resolve(true, true, false),
        Err(EniError::Unverifiable("route")),
        "the leader's namespace holds the default route on its ens6, the thread's ens6 none"
    );
    assert_eq!(
        resolve(true, false, true),
        Err(EniError::Unverifiable("route")),
        "the thread's namespace holds the default route on its ens6"
    );
}

#[test]
fn the_capture_and_the_next_hops_refuse_a_thread_in_another_namespace() {
    let fixture = split();
    let kernel = FakeKernel::new(&fixture.host);
    let eni = (fixture.host)
        .resolve_eni(&FakeMetadata::new(), ENI)
        .expect("premise: the ENI resolves in one namespace");
    let peers = [Ipv4Addr::new(10, 0, 1, 9)];
    assert!(
        fixture.host.net_state(&kernel, "ens6").is_ok(),
        "premise: the capture in one namespace"
    );
    assert!(
        fixture.host.next_hops(&kernel, &eni, &peers).is_ok(),
        "premise: the next hops in one namespace"
    );
    let acts = || (kernel.runs.borrow().len(), kernel.solicits.borrow().len());
    assert!(
        acts().0 > 0,
        "premise: the next hops in one namespace read the neighbors through ip"
    );
    in_another_namespace(&fixture);
    assert_eq!(
        fixture.host.net_state(&kernel, "ens6").map(drop),
        Err(EniError::Unverifiable("addresses")),
        "the capture"
    );
    let before = acts();
    assert_eq!(
        fixture.host.next_hops(&kernel, &eni, &peers).map(drop),
        Err(EniError::Unverifiable("neighbors")),
        "the next hops"
    );
    assert_eq!(
        acts(),
        before,
        "the refused next hops run no command and send no solicitation"
    );
    let runs = kernel.runs.borrow().len();
    let _refused = fixture.host.net_state(&kernel, "ens6");
    assert_eq!(
        kernel.runs.borrow().len(),
        runs,
        "the refused capture feeds no command to ip"
    );
}

const STOCK: &str = "/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\n";

#[test]
fn a_mount_at_a_namespace_file_refuses_the_comparison() {
    let resolve = |cover: &str| {
        let fixture = Fixture::new(512);
        fixture.mounts(&format!("{STOCK}{cover}"));
        resolved(&fixture)
    };
    assert_eq!(
        resolve("tmpfs /mnt/ns/net tmpfs rw 0 0\n"),
        Ok(()),
        "premise: a mount at another path"
    );
    for task in ["self", "thread-self"] {
        assert_eq!(
            resolve(&format!("tmpfs /proc/{task}/ns/net tmpfs rw 0 0\n")),
            Err(EniError::Unverifiable("route")),
            "a mount at {task}/ns/net alone"
        );
    }
    assert_eq!(
        resolve("tmpfs /proc/self/ns tmpfs rw 0 0\n"),
        Err(EniError::Unverifiable("route")),
        "a mount at the ns directory"
    );
}

#[test]
fn each_namespace_file_is_judged_at_its_own_spelled_and_resolved_path() {
    let refused = Err(EniError::Unverifiable("route"));
    let apart = |cover: &str| {
        let fixture = split();
        fixture.mounts(&format!("{STOCK}{cover}"));
        fixture.host.leader_network("route")
    };
    assert_eq!(
        apart(""),
        Ok(()),
        "premise: the two files stand in separate directories, with no mount at either"
    );
    for task in ["self", "thread-self"] {
        assert_eq!(
            apart(&format!("tmpfs /proc/{task}/ns/net tmpfs rw 0 0\n")),
            refused,
            "a mount at {task}/ns/net, a path the other file's lookup does not pass"
        );
    }
    let numbered = |cover: &str| {
        let fixture = Fixture::new(512);
        let proc = &fixture.host.proc;
        fs::rename(proc.join("self"), proc.join("77")).unwrap();
        symlink("77", proc.join("self")).unwrap();
        fixture.mounts(&format!("{STOCK}{cover}"));
        fixture.host.leader_network("route")
    };
    assert_eq!(
        numbered(""),
        Ok(()),
        "premise: both task links lead to the directory 77"
    );
    assert_eq!(
        numbered("tmpfs /proc/77/ns/net tmpfs rw 0 0\n"),
        refused,
        "a mount at the resolved path of both files, which neither spelled path names"
    );
}

/// A mount over a namespace file refuses the comparison under either text for the place of `proc`. The table names
/// a mount below `proc` from the place it prints for the `proc` mount, so where that place is spelled otherwise
/// than the base's canonical name, the record of a mount over the file names neither the file's resolved path nor
/// the file as spelled. `shown_link` holds each record against the file's two paths from the mount's place as
/// well: the file as spelled, and its resolved path, which neither spelled path names where both task links lead
/// to a numbered directory. Each control row is the same table with no mount below `proc`.
#[test]
fn a_mount_at_a_namespace_file_refuses_from_the_place_the_table_names_the_proc_mount_at() {
    let fixture = respelled();
    let host = &fixture.host;
    fs::write(host.proc.join(PLANTED_BASE), "22\n").unwrap();
    let compared = |rows: &str| {
        fixture.table(&format!(
            "{RESPELLED_ROOT}{RESPELLED_SYS}{RESPELLED_PROC}{rows}"
        ));
        host.leader_network("route")
    };
    assert_eq!(
        compared(""),
        Ok(()),
        "control: no mount below proc, the proc mount named in another case than the base's canonical name"
    );
    for task in ["self", "thread-self"] {
        assert_eq!(
            compared(&format!(
                "24 22 0:40 / /host/proc/{task}/ns/net rw - tmpfs tmpfs rw\n"
            )),
            Err(EniError::Unverifiable("route")),
            "a mount at {task}/ns/net, named from the place of the proc mount"
        );
    }
    fs::rename(host.proc.join("self"), host.proc.join("77")).unwrap();
    symlink("77", host.proc.join("self")).unwrap();
    assert_eq!(
        compared(""),
        Ok(()),
        "control: both task links lead to the directory 77, no mount below proc"
    );
    assert_eq!(
        compared("24 22 0:40 / /host/proc/77/ns/net rw - tmpfs tmpfs rw\n"),
        Err(EniError::Unverifiable("route")),
        "a mount at the resolved path of both files, named from the place of the proc mount"
    );
}

fn guarded(second: Result<&str, &str>) -> Result<(), EniError> {
    let fixture = split();
    let table = fixture.host.proc.join("thread-self/mountinfo");
    let mut reads = 0;
    watched(
        || fixture.host.leader_network("route"),
        |path| {
            reads += u32::from(path == table);
            if path == table && reads == 2 {
                let text = second.map_or_else(str::to_owned, |table| mountinfo(table, "/"));
                fs::write(&table, text).unwrap();
            }
        },
    )
}

#[test]
fn a_route_covered_in_the_table_read_behind_the_namespace_reads_refuses() {
    exact_child::run(
        "bind::eni_thread_view_tests::a_route_covered_in_the_table_read_behind_the_namespace_reads_refuses",
        CHILD_DEADLINE,
        || {
            assert_eq!(
                guarded(Ok(STOCK)),
                Ok(()),
                "control: equal identities, and the second table is the first"
            );
            assert_eq!(
                guarded(Ok(&format!("{STOCK}tmpfs /mnt/ns/net tmpfs rw 0 0\n"))),
                Ok(()),
                "control: equal identities, and the second table adds a mount off both routes"
            );
            let refused = Err(EniError::Unverifiable("route"));
            for cover in [
                "/proc/self/ns/net",
                "/proc/thread-self/ns/net",
                "/proc/self/ns",
                "/proc/thread-self",
            ] {
                assert_eq!(
                    guarded(Ok(&format!("{STOCK}tmpfs {cover} tmpfs rw 0 0\n"))),
                    refused,
                    "equal identities, and the second table alone lists a tmpfs at {cover}"
                );
            }
            assert_eq!(
                guarded(Err("20 20 0:20 / / rw\n")),
                refused,
                "equal identities, and a second table whose record lacks its separator"
            );
        },
    );
}

#[test]
fn the_second_table_is_read_behind_both_namespace_reads() {
    exact_child::run(
        "bind::eni_thread_view_tests::the_second_table_is_read_behind_both_namespace_reads",
        CHILD_DEADLINE,
        || {
            let observed = |cover: bool| {
                let fixture = split();
                let proc = &fixture.host.proc;
                let table = proc.join("thread-self/mountinfo");
                let (own, leader) = (proc.join("thread-self/ns/net"), proc.join("self/ns/net"));
                let covered = mountinfo(
                    &format!("{STOCK}tmpfs /proc/self/ns/net tmpfs rw 0 0\n"),
                    "/",
                );
                let mut order = Vec::new();
                let answer = watched(
                    || fixture.host.leader_network("route"),
                    |path| {
                        let names = [(&table, "table"), (&own, "own"), (&leader, "leader")];
                        order.extend(
                            names
                                .iter()
                                .filter(|(named, _)| path == **named)
                                .map(|named| named.1),
                        );
                        if cover && path == leader {
                            fs::write(&table, &covered).unwrap();
                        }
                    },
                );
                (answer, order)
            };
            let in_order = vec!["table", "own", "leader", "table"];
            assert_eq!(
                observed(false),
                (Ok(()), in_order.clone()),
                "control: the guard opens the table, reads the metadata of the thread's file \
                 and of the leader's, and opens the table again"
            );
            assert_eq!(
                observed(true),
                (Err(EniError::Unverifiable("route")), in_order),
                "the table lists a mount at the leader's file from the read of that file's \
                 metadata on, the second of the two reads"
            );
        },
    );
}

#[test]
fn a_namespace_file_spelled_outside_the_host_s_root_refuses() {
    let mut fixture = Fixture::new(512);
    assert_eq!(
        fixture.host.leader_network("route"),
        Ok(()),
        "premise: the namespace files are spelled beneath the host's root"
    );
    let alias = fixture.root.join("alias");
    symlink(".", &alias).unwrap();
    fixture.host.root = alias;
    assert_eq!(
        fixture.host.leader_network("route"),
        Err(EniError::Unverifiable("route")),
        "the root is spelled through a link to itself, and proc beside the link"
    );
}

fn copied(from: &Path, to: &Path) {
    fs::create_dir(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let (source, target) = (entry.path(), to.join(entry.file_name()));
        let kind = entry.file_type().unwrap();
        if kind.is_dir() {
            copied(&source, &target);
        } else if kind.is_symlink() {
            symlink(fs::read_link(&source).unwrap(), &target).unwrap();
        } else {
            fs::copy(&source, &target).unwrap();
        }
    }
}

/// The copy of `self/ns/net` has an inode of its own, so the thread's
/// namespace file differs from the leader's.
fn apart(proc: &Path) {
    fs::remove_file(proc.join("thread-self")).unwrap();
    copied(&proc.join("self"), &proc.join("thread-self"));
}

fn replay_refused(error: &BindError) -> bool {
    matches!(error, BindError::Eni(EniError::Unverifiable("network")))
}

#[test]
fn a_release_on_a_thread_in_another_network_namespace_writes_nothing_and_keeps_the_record() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    bind_eni(&binder, None, &FakeMetadata::new()).unwrap();
    let bound = observed(&fixture, ENI_BDF);
    let acts = |binder: &Binder<FakeKernel>| {
        (
            binder.kernel.writes.borrow().len(),
            binder.kernel.runs.borrow().len(),
        )
    };
    let before = acts(&binder);
    apart(&fixture.host.proc);
    let refused = binder.release(&[]).unwrap_err();
    assert!(
        replay_refused(&refused),
        "the release on a thread in another namespace answered {refused:?}"
    );
    assert_eq!(
        (acts(&binder), observed(&fixture, ENI_BDF)),
        (before, bound),
        "the refused release writes no driver attribute and runs no command"
    );
    assert!(
        mappings_path(&fixture.state_dir()).exists(),
        "the refused release keeps the record"
    );
    fs::remove_dir_all(fixture.host.proc.join("thread-self")).unwrap();
    symlink("self", fixture.host.proc.join("thread-self")).unwrap();
    binder.release(&[]).unwrap();
    assert_eq!(
        observed(&fixture, ENI_BDF),
        (Some("ena".into()), None),
        "control: the release on a thread in its leader's namespace"
    );
    assert!(
        binder.kernel.runs.borrow().len() > before.1,
        "control: that release replays the network state"
    );
}

#[test]
fn a_release_of_a_record_with_no_eni_restores_on_a_thread_in_another_network_namespace() {
    let released = |split: bool| {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        let bound = bind_volume(&binder, VOLUME, ALLOWLISTED).unwrap();
        assert!(bound.eni.is_none(), "premise: the record holds no ENI");
        if split {
            apart(&fixture.host.proc);
        }
        let ended = binder.release(&[]).map_err(|error| format!("{error:?}"));
        let recorded = mappings_path(&fixture.state_dir()).exists();
        (ended, observed(&fixture, BDF), recorded)
    };
    let shared = released(false);
    assert_eq!(
        shared,
        (Ok(()), (Some("nvme".into()), None), false),
        "control: the release on a thread in its leader's namespace restores the controller \
         and removes the record"
    );
    assert_eq!(
        released(true),
        shared,
        "the record holds no ENI, so the release replays no network state and restores on a \
         thread in another network namespace as on a shared one"
    );
}

#[test]
fn a_rollback_on_a_thread_moved_to_another_namespace_behind_the_checks_replays_nothing() {
    let rolled_back = |split: bool| {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        binder.kernel.fail.replace(Some("vfio-pci/bind"));
        let proc = fixture.host.proc.clone();
        let action: Action = Box::new(move || {
            if split {
                apart(&proc);
            }
        });
        (binder.kernel.before_write).replace(Some(("vfio-pci/bind", action)));
        let failed = bind_eni(&binder, None, &FakeMetadata::new()).unwrap_err();
        let replayed = (binder.kernel.runs.borrow().iter())
            .filter(|run| run.starts_with("ip link set"))
            .count();
        let recorded = mappings_path(&fixture.state_dir()).exists();
        (failed, replayed, recorded, observed(&fixture, ENI_BDF))
    };
    let (failed, replayed, recorded, state) = rolled_back(false);
    assert!(
        matches!(failed, BindError::Step { step: "bind", .. }),
        "control: {failed:?}"
    );
    assert_eq!(
        (replayed, recorded, state),
        (2, false, (Some("ena".into()), None)),
        "control: in one namespace the rollback replays the MTU and the link state and \
         removes the record"
    );
    let (failed, replayed, recorded, state) = rolled_back(true);
    let BindError::Unrestored(errors) = failed else {
        panic!("the rollback behind the split answered {failed:?}");
    };
    assert!(
        replay_refused(&errors.1),
        "the rollback behind the split answered {:?}",
        errors.1
    );
    assert_eq!(
        (replayed, recorded, state),
        (0, true, (Some("ena".into()), None)),
        "the ENI is back on its driver, no command of the replay ran and the record stays"
    );
}

fn live_namespaces() -> i32 {
    crate::exact_child::child_only();
    if Host::system().leader_network("route") != Ok(()) {
        return SHARED_REFUSED;
    }
    // SAFETY: both calls read this process's credentials.
    let (user, group) = unsafe { (libc::geteuid(), libc::getegid()) };
    // SAFETY: `unshare` takes its flags by value, and the forked copy has
    // one thread.
    if unsafe { libc::unshare(libc::CLONE_NEWUSER) } != 0 {
        return NO_USER_NAMESPACE;
    }
    let mapped = fs::write("/proc/self/setgroups", "deny").is_ok()
        && fs::write("/proc/self/uid_map", format!("0 {user} 1")).is_ok()
        && fs::write("/proc/self/gid_map", format!("0 {group} 1")).is_ok();
    if !mapped {
        return NO_ID_MAP;
    }
    let shared = || Host::system().leader_network("route");
    if !matches!(
        thread::scope(|scope| scope.spawn(shared).join()),
        Ok(Ok(()))
    ) {
        return SHARED_THREAD_REFUSED;
    }
    let on_thread = || {
        // SAFETY: `unshare` takes its flags by value.
        if unsafe { libc::unshare(libc::CLONE_NEWNET) } != 0 {
            return NO_NETWORK_NAMESPACE;
        }
        let named = |task: &str| {
            let file = fs::metadata(format!("/proc/{task}/ns/net")).ok()?;
            Some((file.dev(), file.ino()))
        };
        if !matches!((named("thread-self"), named("self")), (Some(own), Some(leader)) if own != leader)
        {
            return NO_SPLIT;
        }
        match Host::system().leader_network("route") {
            Err(EniError::Unverifiable("route")) => 0,
            _ => SPLIT_ADMITTED,
        }
    };
    thread::scope(|scope| scope.spawn(on_thread).join()).unwrap_or(101)
}

#[test]
fn the_running_host_s_namespace_files_tell_a_thread_in_its_own_network_namespace() {
    exact_child::run(
        "bind::eni_thread_view_tests::the_running_host_s_namespace_files_tell_a_thread_in_its_own_network_namespace",
        CHILD_DEADLINE,
        || {
            // The case forks by itself: its copy's exit code 5 names a network namespace refused
            // on a thread, and `in_a_copy` reads a copy's 5 as a refused `chroot`.
            let copy = unsafe { libc::fork() };
            assert!(copy >= 0, "fork failed");
            if copy == 0 {
                let code = std::panic::catch_unwind(live_namespaces);
                // SAFETY: `_exit` ends the copy before the harness's exit
                // handlers run.
                unsafe { libc::_exit(code.unwrap_or(101)) };
            }
            let mut status = 0;
            // SAFETY: `status` is a valid, writable `c_int`, and `copy` is
            // this process's child.
            assert_eq!(unsafe { libc::waitpid(copy, &mut status, 0) }, copy);
            assert!(libc::WIFEXITED(status), "the copy ended by a signal");
            match libc::WEXITSTATUS(status) {
                0 => {}
                NO_USER_NAMESPACE => panic!("unshare(CLONE_NEWUSER) refused on this host"),
                NO_ID_MAP => panic!("the writes of setgroups, uid_map and gid_map were refused"),
                NO_NETWORK_NAMESPACE => panic!("unshare(CLONE_NEWNET) refused on the thread"),
                SHARED_REFUSED => panic!(
                    "a thread in its leader's network namespace is refused on the running host"
                ),
                SHARED_THREAD_REFUSED => panic!(
                    "a spawned thread in its leader's network namespace is refused on the \
                     running host"
                ),
                NO_SPLIT => panic!(
                    "premise: behind unshare(CLONE_NEWNET) the thread's and the leader's \
                     namespace files read as two files"
                ),
                SPLIT_ADMITTED => panic!(
                    "a thread in a network namespace of its own is admitted on the running host"
                ),
                code => panic!("the copy exited {code}"),
            }
        },
    );
}
