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
//! host, with `EINVAL`. An address leaves the host with its interface
//! where no other interface holds it, and the cases give each interface
//! an address of its own.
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
//! The control runs the same bind and release with the second owner's
//! device lock directory in a tree of its own, where the lock the bind
//! holds is no lock the release takes.
//!
//! A fourth case runs the same two in the other order. The release
//! stands at its route read, with the lock, when the bind starts, and the
//! scripted host answers the two IPv4 route listings of a bind's capture
//! from the routes it holds. The bind waits for the lock, the release
//! restores its route and ends, and the bind's last capture then lists
//! that route and refuses the bind with nothing moved. A bind that held
//! no such lock would make that capture while the release still stood at
//! its read, and detach the interface under the route the release then
//! asks for.

use std::cell::Cell;
use std::fs::{self, File};
use std::io;
use std::net::Ipv4Addr;
use std::os::fd::BorrowedFd;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use super::binder::{BindError, BindRequest, Binder, EniRequest, mappings_path};
use super::binder_tests::{
    ALLOWLISTED, PEERS, SECONDARY_BDF, bind_eni, new_binder, with_secondary,
};
use super::eni::{EniError, HostRoutes, IP_SHOW};
use super::fake_routes4;
use super::fixture::{
    ENI, ENI_BDF, FakeKernel, FakeMetadata, Fixture, ROUTE_READ, lock_requests, neighbor_entry,
    one_answer,
};
use super::host::{Census, Host, Kernel, Started, run_once_finished};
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
    /// The route reads that were answered to a request that waited on the
    /// route-step lock.
    waited: usize,
    /// The releases that have ended, and the binds that a route read is
    /// held back for.
    ended: usize,
    /// Each route that the host refused for its preferred source, with the
    /// interface index of the device it was asked on.
    refused: Vec<(String, u32)>,
}

impl Held {
    /// What `ip` prints for the main-table routes of `interface` in a
    /// listing by its device: each without its device.
    fn own(&self, interface: Interface) -> String {
        (self.routes.iter())
            .filter(|(_, index)| *index == interface.index)
            .map(|(words, _)| format!("{words} \n"))
            .collect()
    }

    /// What `ip` prints for every route of the host: each main-table
    /// route under its device's name, and the local-table entry of each
    /// address.
    fn complete(&self) -> String {
        let mut listed = String::new();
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
        listed
    }

    /// What `ip` prints for the route read of `interface`: its own routes
    /// with the local-table entry of its address, then every route of the
    /// host under its device's name.
    fn listed(&self, interface: Interface) -> String {
        let address = interface.address;
        format!(
            "{}local {address} table local proto kernel scope host src {address} \n{}",
            self.own(interface),
            self.complete()
        )
    }

    /// Writes the route `words` on the device at `index` as the kernel
    /// answers `ip route replace` and `ip route append`: a route whose
    /// preferred source is no address of the host is refused with
    /// `EINVAL` and noted, a replace whose exact match stands first under
    /// its key changes nothing, a replace with no exact match writes over
    /// the first route of the key or adds the key's first route, an append
    /// with no exact match adds its route behind the key's routes, and
    /// every other write is refused.
    fn write(&mut self, verb: &str, words: &str, index: u32) -> io::Result<()> {
        let local = |address: &str| self.addressed.iter().any(|held| held.address == address);
        if source(words).is_some_and(|address| !local(address)) {
            self.refused.push((words.to_owned(), index));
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
    /// another device whose preferred source is that address. No other
    /// interface of a case holds that address, so no route of that source
    /// stays.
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
    /// or a bind that the read is held back for has ended, or a request
    /// waits on the route-step lock of the device locks' directory: a
    /// release or a bind that waits there goes no further until the lock's
    /// holder lets go. It counts a read that it answers to such a request.
    fn read(&self, interface: Interface) -> String {
        let mut held = self.held();
        let listed = held.listed(interface);
        held.reads += 1;
        self.changed.notify_all();
        let until = Instant::now() + HELD;
        while held.reads < self.readers && held.ended == 0 {
            if self.waits() {
                held.waited += 1;
                break;
            }
            assert!(
                Instant::now() < until,
                "the other owner neither read its routes, nor ended, nor waited on the route-step lock"
            );
            held = self.looked(held);
        }
        listed
    }

    /// The interface index of each device that holds the route `words` on
    /// the host, sorted.
    fn holders(&self, words: &str) -> Vec<u32> {
        let held = self.held();
        let of = held.routes.iter().filter(|(held, _)| held == words);
        let mut holders: Vec<u32> = of.map(|(_, index)| *index).collect();
        holders.sort_unstable();
        holders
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
/// its route read from them, answers the two IPv4 route listings of a
/// bind's capture of its interface from them, takes its interface off the
/// host's routes where a write unbinds it from `ena`, as a bind's detach
/// does, and leaves every other run and write to the fake kernel. It holds
/// a release's record to its place at each route command it takes.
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

    /// This kernel answers each listing itself, in [`run`](Self::run): a
    /// route read from the scripted host's one route table, listed whole
    /// under that table's lock, and every other listing from the fake
    /// kernel's scripted table. One answer is whole there, so a settled
    /// listing run is its plain listing run, held to `census`.
    fn start_settled_listing<'k>(
        &'k self,
        program: &str,
        args: &[&str],
        census: Option<Box<Census<'k>>>,
    ) -> io::Result<Box<dyn Started + 'k>> {
        Ok(one_answer(self.start_listing(program, args, None)?, census))
    }

    fn run(&self, program: &str, args: &[&str], input: &str) -> io::Result<String> {
        // The route read of a restore: its two listings and no other line, the first by the
        // interface index of the release's device.
        let read = HostRoutes::shows(&format!("if{}", self.interface.index));
        match (program, args) {
            ("ip", ["-batch", "-"]) => self.batch(input),
            ("ip", shows) if shows == IP_SHOW && read.as_deref() == Some(input) => {
                Ok(self.routes.read(self.interface))
            }
            // The listing of the IPv4 routes of every table, which a bind's capture alone asks
            // for as the tool's JSON: the fake prints the host's table of this instant in that
            // form, from the printed listings of it.
            ("ip", ["-4", "-json", "-details", "-N"]) => {
                let held = self.routes.held();
                let listings = [
                    (
                        format!("ip -4 -o route show table all dev {}", self.interface.name),
                        held.own(self.interface),
                    ),
                    (ROUTE_READ[1].to_owned(), held.complete()),
                ];
                drop(held);
                let scripted = listings.map(|(line, listed)| (line, Some(listed)));
                self.inner.outputs.borrow_mut().extend(scripted);
                fake_routes4::list(&self.inner);
                self.inner.run(program, args, input)
            }
            _ => self.inner.run(program, args, input),
        }
    }

    /// No process is started here, so no program holds the file: the run is [`run`](Self::run)'s.
    fn run_holding(
        &self,
        program: &str,
        args: &[&str],
        input: &str,
        _: BorrowedFd<'_>,
    ) -> io::Result<String> {
        self.run(program, args, input)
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

/// Marks a release as ended when it returns or panics, and a bind that a
/// route read is held back for, so that read is answered.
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
) -> Result<(), BindError> {
    let _ending = Ending(routes);
    let kernel = Hosted {
        inner: fake_routes4::kernel(host),
        routes,
        interface,
        record: mappings_path(&state_dir),
    };
    let binder = Binder {
        host: host.clone(),
        kernel,
        state_dir,
    };
    binder.release(&[])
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
    fake_routes4::list(&binder.kernel);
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
    fake_routes4::list(&binder.kernel);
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
    let answers = thread::scope(|scope| {
        let first = scope.spawn(|| release(hosts[0], &routes, first_dir.clone(), FIRST));
        let second = scope.spawn(|| {
            routes.await_a_read();
            release(hosts[1], &routes, second_dir.clone(), SECOND)
        });
        [first.join(), second.join()].map(|ended| match ended {
            Ok(answer) => answer.map_err(|error| format!("{error:?}")),
            Err(_) => Err("the release panicked".to_owned()),
        })
    });
    Left {
        answers,
        kept: [&first_dir, &second_dir].map(|state_dir| mappings_path(state_dir).exists()),
        drivers: [hosts[0].driver(ENI_BDF), hosts[1].driver(SECONDARY_BDF)],
        holders: routes.holders(GATEWAY_ROUTE),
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

/// When the second owner's release starts beside the first owner's bind.
#[derive(Clone, Copy)]
enum Start {
    /// At the bind's first driver write of its interface: behind the bind's
    /// last capture and ahead of its detach. The bind goes on once the
    /// release has ended or waits on the route-step lock.
    InTheGap,
    /// Ahead of the bind, which starts once the release stands at its route
    /// read. The host holds that read's answer back until the bind waits
    /// on the route-step lock or has ended.
    AheadOfTheBind,
}

/// What a bind of the first owner's interface and a release of the second
/// owner's record left over one scripted host.
struct Beside {
    /// Whether the second owner's record held [`SOURCED_ROUTE`] ahead of
    /// both.
    sourced: bool,
    /// The bytes of that record ahead of both, and behind both.
    recorded: Option<Vec<u8>>,
    kept: Option<Vec<u8>>,
    /// The bind's answer, the driver writes it made, and whether its record
    /// stands behind it.
    bound: Result<(), BindError>,
    writes: usize,
    bound_record: bool,
    /// The release's answer: `None` where the release did not start or
    /// panicked.
    released: Option<Result<(), BindError>>,
    /// For a release that started in the gap, whether it waited on the
    /// route-step lock there.
    waited: Option<bool>,
    /// The route reads the host answered to a request that waited on the
    /// route-step lock, and each route it refused for its source.
    answered_to_a_wait: usize,
    refused: Vec<(String, u32)>,
    /// The interface index of each device that holds [`SOURCED_ROUTE`] on
    /// the host, and each interface's driver.
    holders: Vec<u32>,
    drivers: [Option<String>; 2],
}

/// Binds the first owner's interface in the tree `first`, where it stands
/// on `ena` with its address, beside a release of the second owner's
/// record in the tree `second`, whose gateway route's preferred source is
/// that address, over one scripted host. The release runs on a thread of
/// its own from the instant `start` names, and every way out of the bind
/// joins it ahead of the fixtures' end.
///
/// `second` is `first` for two owners of one host, who share its device
/// locks' directory. Another tree gives the second owner a directory of
/// its own, as two owners have where a deployment gives each another
/// `/run/kestrike-bind`: such owners share no route-step lock. Of two
/// trees the owners share [`Routes`] alone.
fn bound_beside_a_release(first: &Tree, second: &Tree, start: Start) -> Beside {
    let (fixture, metadata) = first;
    let second_dir = second_bound(second, SOURCED_ROUTE);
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
        readers: match start {
            Start::InTheGap => 1,
            Start::AheadOfTheBind => 2,
        },
    });
    let (go, word) = mpsc::channel();
    let waited = Rc::new(Cell::new(None));
    let (bound, writes, released) = thread::scope(|scope| {
        let (host, hosted) = (&second.0.host, &*routes);
        // No word comes where the bind ended ahead of the write that starts the release.
        let released = scope.spawn(move || {
            word.recv().ok()?;
            Some(release(host, hosted, second_dir, SECOND))
        });
        let (bound, writes) = {
            let binder = Binder {
                host: fixture.host.clone(),
                kernel: Hosted {
                    inner: fake_routes4::kernel(&fixture.host),
                    routes: &routes,
                    interface: FIRST,
                    record: mappings_path(&fixture.state_dir()),
                },
                state_dir: fixture.state_dir(),
            };
            match start {
                Start::InTheGap => {
                    let (routes, waited) = (Arc::clone(&routes), Rc::clone(&waited));
                    let in_the_gap = move || {
                        // A word that finds no thread shows as a release that did not start.
                        let _ = go.send(());
                        waited.set(Some(routes.await_an_end_or_a_wait()));
                    };
                    let first_write = ("0000:00:06.0/driver_override", Box::new(in_the_gap) as _);
                    binder.kernel.inner.before_write.replace(Some(first_write));
                }
                Start::AheadOfTheBind => {
                    let _ = go.send(());
                    routes.await_a_read();
                }
            }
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
            // The bind's end answers a route read that the host still holds back for it.
            let _ending = Ending(&routes);
            let bound = binder.bind(&request).map(drop);
            (bound, binder.kernel.inner.writes.borrow().len())
        };
        (bound, writes, released.join().ok().flatten())
    });
    let holders = routes.holders(SOURCED_ROUTE);
    let held = routes.held();
    Beside {
        sourced,
        recorded,
        kept: fs::read(&record).ok(),
        bound,
        writes,
        bound_record: mappings_path(&fixture.state_dir()).exists(),
        released,
        waited: waited.get(),
        answered_to_a_wait: held.waited,
        refused: held.refused.clone(),
        holders,
        drivers: [
            fixture.host.driver(ENI_BDF),
            second.0.host.driver(SECONDARY_BDF),
        ],
    }
}

/// Holds what a bind and a release that started at the bind's first driver
/// write left to the release's record kept or its route on its own device,
/// and then to the release's wait on the route-step lock, the bind ended
/// `Ok` with its interface on `vfio-pci`, and the release failed at its
/// `network` step on the route the host refused, with its record as its
/// bind wrote it and the route on no device.
fn the_release_waited_for_the_move_and_kept_its_record(left: Beside) {
    assert_eq!(
        (
            ENI_BDF,
            left.sourced,
            left.recorded.is_some(),
            left.released.is_some()
        ),
        ("0000:00:06.0", true, true, true),
        "premise: (the first interface's address, which the armed write names; the second owner's record \
         holds the route with its source; the record's bytes read; the release started at that write)"
    );
    let bound = left.bound.map_err(|error| format!("{error:?}"));
    assert!(
        left.kept.is_some() || left.holders == [SECOND.index],
        "a release removed its record and its route is off the host: the bind answered {bound:?}, the \
         release {:?}, and the devices {:?} hold the route",
        left.released,
        left.holders
    );
    let at_its_network_step = matches!(
        &left.released,
        Some(Err(BindError::Step {
            step: "network",
            ..
        }))
    );
    let on = |driver: &str| Some(driver.to_owned());
    assert_eq!(
        (
            left.waited,
            bound,
            at_its_network_step,
            left.refused,
            left.kept == left.recorded,
            left.holders,
            left.drivers
        ),
        (
            Some(true),
            Ok(()),
            true,
            vec![(SOURCED_ROUTE.to_owned(), SECOND.index)],
            true,
            Vec::new(),
            [on("vfio-pci"), on("ena")]
        ),
        "(the release waited on the route-step lock between the bind's last capture and its detach, the \
         bind's answer, the release failed its network step, the routes the host refused for their source, \
         the release's record as its bind wrote it, the devices that hold the route, each interface's \
         driver): the release answered {:?}",
        left.released
    );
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
/// the release then fails its `network` step on the route the host
/// refused, since the route's source left the host with the detach. Its
/// record stands as its bind wrote it, and no device holds the route.
///
/// The wrong build this rejects is a bind that holds no route-step lock
/// across its last capture and its move: there the release restores the
/// route and removes its record inside the gap, and the detach then takes
/// the route off the host with the address, behind a release that ended
/// `Ok`.
#[test]
fn a_release_beside_another_owner_s_bind_waits_for_the_move_and_keeps_its_record() {
    let host = with_secondary();
    let left = bound_beside_a_release(&host, &host, Start::InTheGap);
    the_release_waited_for_the_move_and_kept_its_record(left);
}

/// The control of the case above: the same bind and release with the
/// second owner's device lock directory in a tree of its own, so the
/// route-step lock the bind holds is no lock the release takes. It stands
/// for the build the case rejects, a bind that holds no lock the release
/// takes: the release finds its own lock free at the bind's first driver
/// write, restores its route while the route's source is still on the
/// host, removes its record and ends `Ok`, and the bind's detach then
/// takes the route off the host with the address. The judgment of the
/// case fails on the record removed with its route off the host.
#[test]
#[should_panic(
    expected = "a release removed its record and its route is off the host: the bind answered Ok(()), the release Some(Ok(())), and the devices [] hold the route"
)]
fn a_release_that_shares_no_route_step_lock_with_a_bind_removes_its_record_and_loses_its_route() {
    let left = bound_beside_a_release(&with_secondary(), &with_secondary(), Start::InTheGap);
    the_release_waited_for_the_move_and_kept_its_record(left);
}

/// The same bind and release in the other order. The second owner's
/// release starts first, and the first owner's bind once the release
/// stands at its route read, where it holds the route-step lock. The host
/// answers that read once the bind waits on the lock.
///
/// The bind waits there for the release's route step. The release
/// restores its route, whose source is the address of the bind's
/// interface, removes its record and ends `Ok`. The bind's last capture
/// then lists that route on the release's device and refuses the bind:
/// it makes no driver write, leaves its interface on `ena` and no record,
/// and the route stands on the host.
///
/// The wrong build this rejects is a bind that holds no route-step lock
/// across its last capture and its move: there the bind makes that capture
/// while the release stands at its read, lists no such route and detaches
/// its interface, and the release then asks the host for a route whose
/// source has left it.
#[test]
fn a_bind_beside_another_owner_s_release_waits_for_the_restore_and_refuses_at_its_route() {
    let host = with_secondary();
    let left = bound_beside_a_release(&host, &host, Start::AheadOfTheBind);
    assert_eq!(
        (left.sourced, left.recorded.is_some()),
        (true, true),
        "premise: (the second owner's record holds the route with its source, the record's bytes read)"
    );
    let at_the_route = matches!(
        &left.bound,
        Err(BindError::Eni(EniError::Unverifiable("routes")))
    );
    let released = left
        .released
        .map(|answer| answer.map_err(|error| format!("{error:?}")));
    let on = |driver: &str| Some(driver.to_owned());
    assert_eq!(
        (
            left.answered_to_a_wait,
            released,
            at_the_route,
            left.writes,
            left.bound_record,
            left.kept.is_some(),
            left.holders,
            left.refused,
            left.drivers
        ),
        (
            1,
            Some(Ok(())),
            true,
            0,
            false,
            false,
            vec![SECOND.index],
            Vec::new(),
            [on("ena"), on("ena")]
        ),
        "(the release's route read was answered to the bind's wait on the route-step lock, the release's \
         answer, the bind refused at the routes its last capture listed, the bind's driver writes, the \
         bind's record left, the release's record left, the devices that hold the release's route, the \
         routes the host refused for their source, each interface's driver): the bind answered {:?}",
        left.bound
    );
}
