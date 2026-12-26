//! Two releases of two owners at once, each of an interface whose record
//! holds one gateway route under one key, with no address behind it.
//!
//! The kernel finds a main-table IPv4 route by its destination, type of
//! service and metric, whatever device holds it: `ip route replace` with no
//! exact match writes over the first route of the key, and `ip route
//! append` adds its route behind the key's routes. A release reads the
//! host's routes between its addresses and its routes and replaces a
//! recorded route whose key no route of another device held at that read.
//! Where each of two releases reads before the other writes, each chooses
//! `replace`, and the later replace writes over the earlier one's route.
//!
//! The case binds the fixture's ENI and its second interface under two
//! state directories, each while the other's routes are off the host, and
//! releases both over one scripted host ([`Routes`]) that holds the routes
//! the two releases write and answers each route read from them. The
//! second release starts once the first stands at its route read, so one
//! release at a time changes the fixture's tree, and the host holds each
//! route read's answer back until the other release's read stands as well
//! or cannot be made. The control releases the same two records with the
//! second owner's device lock directory in a tree of its own.
//!
//! The scripted host answers by two more rules of the kernel, each stated
//! here apart from the binder's code. An address that leaves the host, as
//! each address of an interface does when the interface leaves its kernel
//! driver, takes with it each main-table route whose preferred source,
//! `src`, is that address, on whatever device the route stands. And the
//! kernel refuses a route whose preferred source is no address of the
//! host, with `EINVAL`.
//!
//! A third case binds one owner's interface while the other owner's
//! release runs, over the same scripted host. The second owner's record
//! holds a gateway route whose preferred source is the first interface's
//! address, and its release starts between the bind's last capture of the
//! first interface and the bind's first driver write. A bind holds the
//! host's route-step lock from ahead of that capture to the end of the
//! interface's move, so the release waits there, and behind the detach
//! the kernel refuses its route, whose source has left the host: the
//! release fails with its record kept. A bind that held no such lock
//! would let the release restore the route and remove its record ahead of
//! the detach, which then takes the route off the host with the address.

use std::cell::Cell;
use std::fs::{self, File};
use std::io;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use super::binder::{BindRequest, Binder, EniRequest, mappings_path};
use super::binder_tests::{
    ALLOWLISTED, PEERS, SECONDARY_BDF, bind_eni, new_binder, with_secondary,
};
use super::eni::{HostRoutes, IP_SHOW};
use super::fixture::{
    ENI, ENI_BDF, FakeKernel, FakeMetadata, Fixture, lock_requests, neighbor_entry,
};
use super::host::{Host, Kernel, Started, run_once_finished};
use super::lock::ROUTE_STEP_LOCK;
use super::mappings::Mappings;

/// The gateway route both records hold: one destination and one metric, and
/// no address of either interface derives it.
const GATEWAY_ROUTE: &str = "10.9.0.0/16 via 10.0.1.1";
/// The gateway route of the second owner's record in the case of a bind
/// beside a release: its preferred source is the first interface's
/// address.
const SOURCED_ROUTE: &str = "10.9.0.0/16 via 10.0.1.1 src 10.0.1.5";
/// The ENI ID the fixture's metadata gives its second interface.
const SECOND_ENI: &str = "eni-0bbbbbbbbbbbbbbbb";
/// How long a route read's answer is held back for the other release, and
/// the second release for the first one's read. Both waits end at once in
/// a run that goes as the case states; the bound ends a run that does not.
const HELD: Duration = Duration::from_secs(60);
/// How often a held route read looks for a release that waits on a lock.
const LOOK: Duration = Duration::from_millis(2);

/// One of the two interfaces: its name and interface index on `ena`, its
/// address, and the prefix route the kernel derives from that address, in
/// the words `ip` lists it in by device.
#[derive(Clone, Copy)]
struct Interface {
    name: &'static str,
    index: u32,
    address: &'static str,
    prefix: &'static str,
}

/// The fixture's ENI, whose address holds a metric.
const FIRST: Interface = Interface {
    name: "ens6",
    index: 6,
    address: "10.0.1.5",
    prefix: "10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003",
};
/// The fixture's second interface of the same subnet, whose address holds
/// no metric, so its prefix route stands under another key than the ENI's.
const SECOND: Interface = Interface {
    name: "ens7",
    index: 7,
    address: "10.0.1.7",
    prefix: "10.0.1.0/24 proto kernel scope link src 10.0.1.7",
};

/// A route's key in the kernel's main table: its destination and its
/// metric. No route of the case holds a type of service.
fn key(words: &str) -> (&str, &str) {
    let mut words = words.split_whitespace();
    let destination = words.next().unwrap_or_default();
    let metric = words.skip_while(|word| *word != "metric").nth(1);
    (destination, metric.unwrap_or("0"))
}

/// A route's preferred source: the address behind its `src` word.
fn source(words: &str) -> Option<&str> {
    let mut words = words.split_whitespace();
    words.find(|word| *word == "src")?;
    words.next()
}

/// What the scripted host holds for the two owners.
#[derive(Default)]
struct Held {
    /// The host's main-table routes, in the kernel's order under each key:
    /// each route's words as `ip` lists it by device, and the interface
    /// index of its device.
    routes: Vec<(String, u32)>,
    /// The interfaces that hold their address on the host: each whose
    /// address a release has put back, and each that a case starts on
    /// `ena`.
    addressed: Vec<Interface>,
    /// The route reads made so far.
    reads: usize,
    /// The releases that have ended.
    ended: usize,
}

impl Held {
    /// What `ip` prints for the route read of `interface`: its own routes
    /// with the local-table entry of its address, then every route of the
    /// host under its device's name, then `links`.
    fn listed(&self, interface: Interface, links: &str) -> String {
        let mut listed = String::new();
        for (words, _) in (self.routes.iter()).filter(|(_, index)| *index == interface.index) {
            listed.push_str(&format!("{words} \n"));
        }
        let address = interface.address;
        listed.push_str(&format!(
            "local {address} table local proto kernel scope host src {address} \n"
        ));
        for (words, index) in &self.routes {
            let of = |held: &&Interface| held.index == *index;
            let name = self.addressed.iter().find(of).map(|held| held.name);
            let mut words: Vec<&str> = words.split_whitespace().collect();
            // `ip` names a route's device behind its gateway, or behind its destination.
            let at = if words.get(1) == Some(&"via") { 3 } else { 1 };
            words.splice(
                at..at,
                ["dev", name.expect("a route's device is addressed")],
            );
            listed.push_str(&format!("{} \n", words.join(" ")));
        }
        for Interface { name, address, .. } in &self.addressed {
            listed.push_str(&format!(
                "local {address} dev {name} table local proto kernel scope host src {address} \n"
            ));
        }
        listed + links
    }

    /// Writes the route `words` on the device at `index` as the kernel
    /// answers `ip route replace` and `ip route append`: a route whose
    /// preferred source is no address of the host is refused with
    /// `EINVAL`, a replace whose exact match stands first under its key
    /// changes nothing, a replace with no exact match writes over the first
    /// route of the key or adds the key's first route, an append with no
    /// exact match adds its route behind the key's routes, and every other
    /// write is refused.
    fn write(&mut self, verb: &str, words: &str, index: u32) -> io::Result<()> {
        let local = |address: &str| self.addressed.iter().any(|held| held.address == address);
        if source(words).is_some_and(|address| !local(address)) {
            return Err(io::Error::from_raw_os_error(libc::EINVAL));
        }
        let under = |(held, _): &(String, u32)| key(held) == key(words);
        let first = self.routes.iter().position(under);
        let exact = (self.routes.iter()).position(|(held, of)| held == words && *of == index);
        match (verb, exact) {
            ("replace", Some(at)) if first == Some(at) => {}
            ("replace", None) => match first {
                Some(first) => self.routes[first] = (words.to_owned(), index),
                None => self.routes.push((words.to_owned(), index)),
            },
            ("append", None) => self.routes.push((words.to_owned(), index)),
            _ => return Err(io::Error::from_raw_os_error(libc::EEXIST)),
        }
        Ok(())
    }

    /// Takes `interface` off the host's routes as the kernel answers its
    /// unbind from its kernel driver: its address leaves the host, and
    /// with the address each route of the interface and each route of
    /// another device whose preferred source is that address.
    fn left(&mut self, interface: Interface) {
        self.addressed.retain(|held| held.index != interface.index);
        self.routes.retain(|(words, index)| {
            *index != interface.index && source(words) != Some(interface.address)
        });
    }
}

/// The scripted host the two owners share: the routes it holds, and the
/// device locks' directory of the fixture's host.
struct Routes {
    held: Mutex<Held>,
    changed: Condvar,
    locks: PathBuf,
    /// How many route reads the host holds back for one another: a read's
    /// answer waits until that many reads stand.
    readers: usize,
}

impl Routes {
    fn held(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether a lock request of this process waits on the route-step lock
    /// of the device locks' directory.
    fn waits(&self) -> bool {
        lock_requests(&self.locks).contains(&(ROUTE_STEP_LOCK.to_owned(), true))
    }

    /// Lets go of `held` until the host changes or [`LOOK`] has passed.
    fn looked<'h>(&self, held: MutexGuard<'h, Held>) -> MutexGuard<'h, Held> {
        match self.changed.wait_timeout(held, LOOK) {
            Ok((held, _)) => held,
            Err(poisoned) => poisoned.into_inner().0,
        }
    }

    /// Answers the route read of `interface`, made at this call, once as
    /// many reads stand as the host holds back for one another, a release
    /// has ended, or a release waits on the route-step lock of the device
    /// locks' directory: a release that waits there makes no read until
    /// the lock's holder lets go.
    fn read(&self, interface: Interface, links: &str) -> String {
        let mut held = self.held();
        let listed = held.listed(interface, links);
        held.reads += 1;
        self.changed.notify_all();
        let until = Instant::now() + HELD;
        while held.reads < self.readers && held.ended == 0 && !self.waits() {
            assert!(
                Instant::now() < until,
                "the other release neither read its routes, nor ended, nor waited on the route-step lock"
            );
            held = self.looked(held);
        }
        listed
    }

    /// Waits until a release stands at its route read.
    fn await_a_read(&self) {
        let until = Instant::now() + HELD;
        let mut held = self.held();
        while held.reads == 0 && held.ended == 0 {
            assert!(
                Instant::now() < until,
                "the first release made no route read"
            );
            held = self.looked(held);
        }
    }

    /// Waits until a release has ended or waits on the route-step lock of
    /// the device locks' directory, and returns whether one waits there.
    fn await_an_end_or_a_wait(&self) -> bool {
        let until = Instant::now() + HELD;
        let mut held = self.held();
        loop {
            if held.ended > 0 {
                return false;
            }
            if self.waits() {
                return true;
            }
            assert!(
                Instant::now() < until,
                "the release neither ended nor waited on the route-step lock"
            );
            held = self.looked(held);
        }
    }

    fn ended(&self) {
        self.held().ended += 1;
        self.changed.notify_all();
    }
}

/// The fake kernel of one owner's release or bind over the scripted host:
/// it takes a release's route commands to the host's routes and answers
/// its route read from them, takes its interface off the host's routes
/// where a write unbinds it from `ena`, as a bind's detach does, and
/// leaves every other run and write to the fake kernel. It holds a
/// release's record to its place at each route command it takes.
struct Hosted<'r> {
    inner: FakeKernel,
    routes: &'r Routes,
    interface: Interface,
    /// The mappings file of the owner's state directory.
    record: PathBuf,
}

impl Hosted<'_> {
    /// Runs each line of `input` as `ip -batch -` does, stopping at the
    /// first that fails. A route command writes to the host's routes, and
    /// the release's record still stands behind it. The kernel derives the
    /// interface's prefix route once an address command has put its
    /// address back, and adds it behind the routes of its key, as an
    /// append does.
    ///
    /// # Panics
    ///
    /// Where a route command names another device than the release's own,
    /// and where the release's record is gone at one of its route commands.
    fn batch(&self, input: &str) -> io::Result<String> {
        let device = format!("if{}", self.interface.index);
        for line in input.lines() {
            let words: Vec<&str> = line.split_whitespace().collect();
            match words[..] {
                [
                    "route",
                    verb @ ("replace" | "append"),
                    ref route @ ..,
                    "dev",
                    named,
                ] => {
                    assert_eq!(named, device, "a release names its own interface");
                    (self.routes.held()).write(verb, &route.join(" "), self.interface.index)?;
                    assert!(
                        self.record.exists(),
                        "a release's record left ahead of one of its route commands: {line}"
                    );
                }
                _ => {
                    self.inner.run("ip", &["-batch", "-"], line)?;
                    let mut held = self.routes.held();
                    let returned = |held: &Interface| held.index == self.interface.index;
                    if words.first() == Some(&"addr") && !held.addressed.iter().any(returned) {
                        held.addressed.push(self.interface);
                        held.write("append", self.interface.prefix, self.interface.index)?;
                    }
                }
            }
        }
        Ok(String::new())
    }
}

impl Kernel for Hosted<'_> {
    fn write(&self, path: &Path, value: &str) -> io::Result<()> {
        self.inner.write(path, value)?;
        if path.ends_with("drivers/ena/unbind") {
            self.routes.held().left(self.interface);
        }
        Ok(())
    }

    fn start<'k>(&'k self, program: &str, args: &[&str]) -> io::Result<Box<dyn Started + 'k>> {
        Ok(run_once_finished(self, program, args, None))
    }

    fn run(&self, program: &str, args: &[&str], input: &str) -> io::Result<String> {
        // The route read of a restore: its three listings and no other line, the first by the
        // interface index of the release's device.
        let read = HostRoutes::shows(&format!("if{}", self.interface.index));
        match (program, args) {
            ("ip", ["-batch", "-"]) => self.batch(input),
            ("ip", shows) if shows == IP_SHOW && read.as_deref() == Some(input) => {
                let links = self.inner.run("ip", &["-4", "-o", "link", "show"], "")?;
                Ok(self.routes.read(self.interface, &links))
            }
            _ => self.inner.run(program, args, input),
        }
    }

    fn solicit(&self, netdev: &str, hop: Ipv4Addr) -> io::Result<()> {
        self.inner.solicit(netdev, hop)
    }

    fn settle(&self, interval: Duration) {
        self.inner.settle(interval);
    }

    fn now(&self) -> Instant {
        self.inner.now()
    }

    fn open_group(&self, path: &Path) -> io::Result<File> {
        self.inner.open_group(path)
    }

    fn group_status(&self, group: &File) -> io::Result<u32> {
        self.inner.group_status(group)
    }

    fn open_device(&self, node: &Path, claim: bool) -> io::Result<File> {
        self.inner.open_device(node, claim)
    }

    fn device_geometry(&self, device: &File) -> io::Result<(u32, u64)> {
        self.inner.device_geometry(device)
    }

    fn block_size(&self, device: &File) -> io::Result<u32> {
        self.inner.block_size(device)
    }

    fn set_block_size(&self, device: &File, size: u32) -> io::Result<()> {
        self.inner.set_block_size(device, size)
    }

    fn sync_device(&self, device: &File) -> io::Result<()> {
        self.inner.sync_device(device)
    }
}

/// Marks a release as ended when it returns or panics, so a route read
/// held for it is answered.
struct Ending<'r>(&'r Routes);

impl Drop for Ending<'_> {
    fn drop(&mut self) {
        self.0.ended();
    }
}

/// Releases the record of `state_dir`, whose interface is `interface`, on
/// the calling thread over the scripted host.
fn release(
    host: &Host,
    routes: &Routes,
    state_dir: PathBuf,
    interface: Interface,
) -> Result<(), String> {
    let _ending = Ending(routes);
    let kernel = Hosted {
        inner: FakeKernel::new(host),
        routes,
        interface,
        record: mappings_path(&state_dir),
    };
    let binder = Binder {
        host: host.clone(),
        kernel,
        state_dir,
    };
    binder.release(&[]).map_err(|error| format!("{error:?}"))
}

/// One host of the fixture's kind with a second interface, and its metadata.
type Tree = (Fixture, FakeMetadata);

/// Binds the second interface of `tree` under a state directory of its
/// own, with `gateway` behind its prefix route in its record, and returns
/// that directory.
fn second_bound((fixture, metadata): &Tree, gateway: &str) -> PathBuf {
    let state_dir = fixture.root.join("owner-2");
    fs::create_dir_all(&state_dir).expect("premise: the second owner's state directory");
    let binder = Binder {
        state_dir: state_dir.clone(),
        ..new_binder(fixture)
    };
    let listing = format!("ip -4 -o route show table all dev {}", SECOND.name);
    let routes = Some(format!("{} \n{gateway} \n", SECOND.prefix));
    binder.kernel.outputs.borrow_mut().insert(listing, routes);
    let entry = neighbor_entry("10.0.1.9", Some("0a:00:00:00:01:09"), "REACHABLE");
    fixture.neighbor(SECOND.name, &entry);
    let manifest = Fixture::manifest_of(&fixture.host);
    let request = BindRequest {
        device: None,
        eni: Some(EniRequest {
            id: SECOND_ENI,
            peers: &PEERS[..1],
            metadata,
        }),
        posture: ALLOWLISTED,
        wc: &manifest,
        others: &[],
    };
    (binder.bind(&request)).expect("premise: the second owner's bind succeeds");
    state_dir
}

/// What two releases at once left: each release's answer, whether each
/// record stayed, each interface's driver, and the interface index of each
/// device that holds the gateway route on the scripted host.
struct Left {
    answers: [Result<(), String>; 2],
    kept: [bool; 2],
    drivers: [Option<String>; 2],
    holders: Vec<u32>,
}

/// Binds the fixture's ENI in the tree `first` and the second interface in
/// the tree `second`, each under a state directory of its own, each while
/// the other's routes are off the host and with the gateway route behind
/// its prefix route. It then releases both at once over one scripted host,
/// the second from the instant the first stands at its route read.
///
/// `second` is `first` for two owners of one host, who share its device
/// locks' directory. Another tree gives the second owner a directory of
/// its own, as two owners have where a deployment gives each another
/// `/run/kestrike-bind`: such owners share no route-step lock.
fn released_at_once(first: &Tree, second: &Tree) -> Left {
    let binder = new_binder(&first.0);
    let listing = format!("ip -4 -o route show table all dev {}", FIRST.name);
    let routes = Some(format!("{} \n{GATEWAY_ROUTE} \n", FIRST.prefix));
    binder.kernel.outputs.borrow_mut().insert(listing, routes);
    bind_eni(&binder, None, &first.1).expect("premise: the first owner's bind succeeds");
    // The first interface is on `vfio-pci` from here on, and its routes are off the host.
    let fixture = &second.0;
    let second_dir = second_bound(second, GATEWAY_ROUTE);
    drop(binder);

    let routes = Routes {
        held: Mutex::default(),
        changed: Condvar::new(),
        locks: first.0.device_locks(),
        readers: 2,
    };
    let first_dir = first.0.state_dir();
    let hosts = [&first.0.host, &fixture.host];
    let answers = std::thread::scope(|scope| {
        let first = scope.spawn(|| release(hosts[0], &routes, first_dir.clone(), FIRST));
        let second = scope.spawn(|| {
            routes.await_a_read();
            release(hosts[1], &routes, second_dir.clone(), SECOND)
        });
        [first.join(), second.join()]
            .map(|ended| ended.unwrap_or_else(|_| Err("the release panicked".to_owned())))
    });
    let mut holders: Vec<u32> = (routes.held().routes.iter())
        .filter(|(words, _)| words == GATEWAY_ROUTE)
        .map(|(_, index)| *index)
        .collect();
    holders.sort_unstable();
    Left {
        answers,
        kept: [&first_dir, &second_dir].map(|state_dir| mappings_path(state_dir).exists()),
        drivers: [hosts[0].driver(ENI_BDF), hosts[1].driver(SECONDARY_BDF)],
        holders,
    }
}

/// Holds what two releases left to both ended `Ok` with their records
/// removed and their interfaces on `ena`, and then to the gateway route of
/// each interface standing on the host.
fn each_route_stands(left: Left) {
    let on_ena = || Some("ena".to_owned());
    assert_eq!(
        (left.answers, left.kept, left.drivers),
        ([Ok(()), Ok(())], [false, false], [on_ena(), on_ena()]),
        "(each release's answer, each record kept, each interface's driver)"
    );
    assert_eq!(
        left.holders,
        [FIRST.index, SECOND.index],
        "a release wrote over the other owner's route: the interface index of each device that holds the \
         gateway route on the host"
    );
}

/// Two owners of one host each bind one interface while the other's routes
/// are off the host, and each record holds the gateway route behind its
/// interface's prefix route. Both are released at once, and each route
/// read is answered once the other's stands or cannot be made. Both
/// releases end `Ok` and remove their records, and the host then holds the
/// gateway route of each interface: neither release wrote over the other's.
#[test]
fn two_releases_of_two_owners_at_once_write_over_no_route_of_one_another() {
    let host = with_secondary();
    each_route_stands(released_at_once(&host, &host));
}

/// The control of the case above: the same binds and releases with the
/// second owner's device lock directory in a tree of its own, so the
/// route-step lock each release holds is no lock of the other's. Each
/// release then reads before the other writes, the later replace writes
/// over the earlier one's route, and the judgment of the case fails on the
/// one gateway route the host is left with. Ahead of that judgment the
/// control holds what was left to one of the two interfaces alone: a host
/// left with no gateway route, or with another holder, is no route written
/// over.
#[test]
#[should_panic(expected = "a release wrote over the other owner's route")]
fn two_releases_that_share_no_route_step_lock_leave_one_route_written_over() {
    let left = released_at_once(&with_secondary(), &with_secondary());
    assert!(
        left.holders == [FIRST.index] || left.holders == [SECOND.index],
        "premise: one of the two interfaces alone holds the gateway route: {:?}",
        left.holders
    );
    each_route_stands(left);
}

/// A bind of one owner beside a release of another, over one scripted
/// host. The second owner's record holds a gateway route whose preferred
/// source is the address of the first owner's interface, which stands on
/// `ena` with that address. The first owner binds its interface, and the
/// second owner's release starts, on a thread of its own, at the bind's
/// first driver write of the interface: behind the bind's last capture and
/// ahead of its detach. The bind goes on once the release has ended or
/// waits on the route-step lock.
///
/// The release waits there for the bind's move, the bind ends `Ok`, and
/// the release then fails its `network` step on the route the kernel
/// refuses, since the route's source left the host with the detach. Its
/// record stands as its bind wrote it, and no device holds the route.
///
/// The wrong build this rejects is a bind that holds no route-step lock
/// across its last capture and its move: there the release restores the
/// route and removes its record inside the gap, and the detach then takes
/// the route off the host with the address, behind a release that ended
/// `Ok`.
#[test]
fn a_release_beside_another_owner_s_bind_waits_for_the_move_and_keeps_its_record() {
    let tree = with_secondary();
    let (fixture, metadata) = &tree;
    let second_dir = second_bound(&tree, SOURCED_ROUTE);
    let record = mappings_path(&second_dir);
    let recorded = fs::read(&record).ok();
    let sourced = Mappings::read(&record).is_ok_and(|mappings| {
        let routes = mappings.eni.map(|eni| eni.net.routes);
        routes.is_some_and(|routes| routes.iter().any(|route| route == SOURCED_ROUTE))
    });
    // The first interface stands on `ena` with its address and the prefix route the kernel derives from it.
    let routes = Arc::new(Routes {
        held: Mutex::new(Held {
            routes: vec![(FIRST.prefix.to_owned(), FIRST.index)],
            addressed: vec![FIRST],
            ..Held::default()
        }),
        changed: Condvar::new(),
        locks: fixture.device_locks(),
        readers: 1,
    });
    let binder = Binder {
        host: fixture.host.clone(),
        kernel: Hosted {
            inner: FakeKernel::new(&fixture.host),
            routes: &routes,
            interface: FIRST,
            record: mappings_path(&fixture.state_dir()),
        },
        state_dir: fixture.state_dir(),
    };
    let (started, waited) = (Rc::new(Cell::new(None)), Rc::new(Cell::new(None)));
    let in_the_gap = {
        let (host, routes, state_dir) = (fixture.host.clone(), Arc::clone(&routes), second_dir);
        let (started, waited) = (Rc::clone(&started), Rc::clone(&waited));
        move || {
            let host_of = Arc::clone(&routes);
            let released = std::thread::spawn(move || release(&host, &host_of, state_dir, SECOND));
            started.set(Some(released));
            waited.set(Some(routes.await_an_end_or_a_wait()));
        }
    };
    let first_write = ("0000:00:06.0/driver_override", Box::new(in_the_gap) as _);
    binder.kernel.inner.before_write.replace(Some(first_write));
    let manifest = Fixture::manifest_of(&fixture.host);
    let request = BindRequest {
        device: None,
        eni: Some(EniRequest {
            id: ENI,
            peers: &PEERS,
            metadata,
        }),
        posture: ALLOWLISTED,
        wc: &manifest,
        others: &[],
    };
    let bound = binder.bind(&request).map(drop);
    let bound = bound.map_err(|error| format!("{error:?}"));
    let released = started.take().map(|released| {
        let ended = released.join();
        ended.unwrap_or_else(|_| Err("the release panicked".to_owned()))
    });
    let holders: Vec<u32> = (routes.held().routes.iter())
        .filter(|(words, _)| words == SOURCED_ROUTE)
        .map(|(_, index)| *index)
        .collect();
    let kept = fs::read(&record).ok();
    let drivers = [ENI_BDF, SECONDARY_BDF].map(|bdf| fixture.host.driver(bdf));
    assert_eq!(
        (ENI_BDF, sourced, recorded.is_some(), released.is_some()),
        ("0000:00:06.0", true, true, true),
        "premise: (the first interface's address, which the armed write names; the second owner's record \
         holds the route with its source; the record's bytes read; the release started at that write)"
    );
    assert!(
        kept.is_some() || holders == [SECOND.index],
        "a release removed its record and its route is off the host: the bind answered {bound:?}, the \
         release {released:?}, and the devices {holders:?} hold the route"
    );
    // The kernel's refusal of the route, `EINVAL`, as the release's `network` step carries it.
    let refused = "Step { step: \"network\", error: Some(Os { code: 22, ";
    let failed = matches!(&released, Some(Err(answer)) if answer.starts_with(refused));
    let on = |driver: &str| Some(driver.to_owned());
    assert_eq!(
        (
            waited.get(),
            bound,
            failed,
            kept == recorded,
            holders,
            drivers
        ),
        (
            Some(true),
            Ok(()),
            true,
            true,
            Vec::new(),
            [on("vfio-pci"), on("ena")]
        ),
        "(the release waited on the route-step lock between the bind's last capture and its detach, the \
         bind's answer, the release failed its network step on the route the kernel refused, the \
         release's record as its bind wrote it, the devices that hold the route, each interface's \
         driver): the release answered {released:?}"
    );
}
