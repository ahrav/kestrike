//! A bind resolves its next hops only after the ENI's recheck, under the ENI's device lock.
//!
//! Resolving the next hops can remove and refresh neighbor entries, a change to the ENI's network state, so it
//! runs once the ownership check passed, under the ENI's device lock, while the ENI is still on `ena` and its
//! network device still names its function.
//!
//! Over the fixture host and its fake kernel: an ENI-only bind through `Binder::bind` whose gateway entry is
//! `STALE`, so a resolution of the next hops flushes that entry and solicits the gateway. The bind's ownership
//! check reads another owner's state directory, whose mappings path is a FIFO. While that read waits, a second
//! thread tries the ENI's device lock, changes the host, and only then feeds the FIFO a valid record of another
//! device, so the change lands after the ENI's first check and before the next hops. In the first test the
//! change removes the ENI's `driver` link; in the second it renames the ENI's network device. Each bind must
//! return `BindError::Changed` with no neighbor flush, no solicitation, no driver write and no mappings file.
//! The third test is the control: the same steps with no change resolve the next hops, under the ENI's device
//! lock, and move the ENI to `vfio-pci`.
//!
//! The other owner's record names another device than the ENI. Each refusal runs with two such records: the
//! record of an ENI-only bind on a second fixture, with the ENI's address replaced, and the record of a bind of
//! the volume alone on a second fixture, which names the controller. The bind under test names no volume: a
//! bind that names the volume walks the host's processes. The last two tests are the controls of
//! `names_another_device`, the premise each run forms on its record.
//!
//! Each test computes its observations into plain values, joins its thread, drops its fixtures, and only
//! then asserts, premises first.

use std::cell::Cell;
use std::fs;
use std::io::{ErrorKind, Write};
use std::net::Ipv4Addr;
use std::rc::Rc;

use super::binder::{BindError, BindRequest, EniRequest, mappings_path};
use super::binder_tests::{ALLOWLISTED, PEERS, new_binder, observed, stale_gateway, untouched};
use super::fixture::{
    BDF, ENI, ENI_BDF, ENI_NETDEV, FakeMetadata, Fixture, VOLUME, make_fifo, release,
};
use super::host::Host;
use super::kind::DeviceRequest;
use super::lock::DeviceLock;

/// The address the other owner's record names in the place of the ENI's.
const OTHER_BDF: &str = "0000:00:09.0";
/// The next hop of the peer outside the ENI's subnet.
const GATEWAY: Ipv4Addr = Ipv4Addr::new(10, 0, 1, 1);
const GATEWAY_MAC: &str = "0a:00:00:00:01:01";

/// What the second thread does to the host while the ownership check waits.
#[derive(Clone, Copy, Debug)]
enum Change {
    Nothing,
    DriverLinkRemoved,
    NetdevRenamed,
}

impl Change {
    /// Makes the change and answers whether the host took it.
    fn make(self, host: &Host) -> bool {
        match self {
            Self::Nothing => true,
            Self::DriverLinkRemoved => fs::remove_file(host.pci(ENI_BDF).join("driver")).is_ok(),
            Self::NetdevRenamed => {
                let net = host.sys.join("class/net");
                fs::rename(net.join(ENI_NETDEV), net.join("ens9")).is_ok()
            }
        }
    }
}

/// How the bind ended, as a value that outlives the fixtures.
#[derive(Debug, PartialEq, Eq)]
enum Ended {
    Bound,
    Changed,
    Other(String),
}

/// The record the other owner's state directory holds while the ownership check reads it.
#[derive(Clone, Copy, Debug)]
enum Fed {
    /// An ENI's record, which names `OTHER_BDF`.
    Eni,
    /// A controller's record, which names the fixture's controller.
    Controller,
}

impl Fed {
    /// The line of the record that names its device.
    fn device_line(self) -> String {
        match self {
            Self::Eni => format!("eni.bdf={OTHER_BDF}"),
            Self::Controller => format!("nvme.bdf={BDF}"),
        }
    }

    /// A valid record of a device other than the fixture's ENI, from a bind on a fixture of its own: an
    /// ENI-only bind's record with the ENI's address replaced by `OTHER_BDF`, or the record of a bind of
    /// the volume alone.
    fn record(self) -> Result<String, String> {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        let manifest = Fixture::manifest_of(&fixture.host);
        let metadata = FakeMetadata::new();
        let (volume, eni) = match self {
            Self::Eni => (
                None,
                Some(EniRequest {
                    id: ENI,
                    peers: &PEERS,
                    metadata: &metadata,
                }),
            ),
            Self::Controller => (Some(VOLUME), None),
        };
        let bound = binder
            .bind(&BindRequest {
                device: volume.map(DeviceRequest::ebs),
                eni,
                posture: ALLOWLISTED,
                wc: &manifest,
                others: &[],
            })
            .map(drop)
            .map_err(|error| format!("{error:?}"));
        let text = fs::read_to_string(mappings_path(&fixture.state_dir()))
            .map_err(|error| error.to_string());
        drop(binder);
        drop(fixture);
        bound?;
        Ok(match self {
            Self::Eni => text?.replace(ENI_BDF, OTHER_BDF),
            Self::Controller => text?,
        })
    }
}

/// Whether the record `text` names another device than the fixture's ENI: it holds `device_line`, and it
/// holds the ENI's address nowhere.
fn names_another_device(text: &str, device_line: &str) -> bool {
    text.lines().any(|line| line == device_line) && !text.contains(ENI_BDF)
}

/// The premises of one run: what must hold for the run to say anything about the property.
#[derive(Debug, PartialEq, Eq)]
struct Premises {
    /// The other owner's record names the device of its kind and not the ENI.
    record_names_another_device: bool,
    /// The ENI's driver and the function its network device names, before the bind.
    before: (Option<String>, Option<String>),
    /// The second thread's try of the ENI's device lock while the ownership check waited on the FIFO.
    lock_during_ownership_check: Result<(), ErrorKind>,
    /// The host took the change, and the FIFO then took the record.
    changed_then_fed: (bool, bool),
}

fn premises_formed() -> Premises {
    Premises {
        record_names_another_device: true,
        before: (Some("ena".to_owned()), Some(ENI_BDF.to_owned())),
        lock_during_ownership_check: Err(ErrorKind::WouldBlock),
        changed_then_fed: (true, true),
    }
}

/// What the bind did, read from the fake kernel's logs and the host after the bind returned.
#[derive(Debug, PartialEq, Eq)]
struct Judged {
    ended: Ended,
    /// Runs of `ip` whose input flushes a neighbor entry.
    flushes: usize,
    /// Each solicitation, as `<hop> dev <netdev>`.
    solicits: Vec<String>,
    /// A try of the ENI's device lock at the first settle of the bind, which a resolution that solicits
    /// reaches; `None` when the bind never settled.
    lock_at_resolution: Option<Result<(), ErrorKind>>,
    /// Whether the kernel saw no driver write.
    no_driver_write: bool,
    /// Whether the bind's state directory holds a mappings file.
    recorded: bool,
    /// The ENI's driver after the bind.
    driver: Option<String>,
}

/// One ENI-only bind whose ownership check waits on another owner's record while a second thread tries
/// the ENI's device lock, makes `change` and feeds the record `fed`.
fn bind_while(change: Change, fed: Fed) -> (Premises, Judged) {
    let record = fed.record();
    let record_names_another_device = record
        .as_ref()
        .is_ok_and(|text| names_another_device(text, &fed.device_line()));
    let record = record.unwrap_or_default();

    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    stale_gateway(&fixture);
    binder
        .kernel
        .answers
        .borrow_mut()
        .insert(GATEWAY, GATEWAY_MAC);
    let lock_at_resolution = Rc::new(Cell::new(None));
    let (seen, locks) = (Rc::clone(&lock_at_resolution), fixture.device_locks());
    binder.kernel.on_settle.borrow_mut().push(Box::new(move || {
        seen.set(Some(
            DeviceLock::acquire(&locks, ENI_BDF)
                .map(drop)
                .map_err(|error| error.kind()),
        ));
    }));
    let before = (
        fixture.host.driver(ENI_BDF),
        fixture.host.netdev_function(ENI_NETDEV),
    );

    let other = fixture.root.join("owner-2");
    let _made = fs::create_dir_all(&other);
    let fifo = mappings_path(&other);
    make_fifo(&fifo);
    let (host, pipe, locks) = (fixture.host.clone(), fifo.clone(), fixture.device_locks());
    let writer = std::thread::spawn(move || {
        // This open returns once the ownership check has opened the FIFO to read it.
        let sink = fs::OpenOptions::new().write(true).open(&pipe);
        let lock = DeviceLock::acquire(&locks, ENI_BDF)
            .map(drop)
            .map_err(|error| error.kind());
        let changed = change.make(&host);
        let fed = sink
            .and_then(|mut sink| sink.write_all(record.as_bytes()))
            .is_ok();
        (lock, changed, fed)
    });
    let manifest = Fixture::manifest_of(&fixture.host);
    let metadata = FakeMetadata::new();
    let result = binder.bind(&BindRequest {
        device: None,
        eni: Some(EniRequest {
            id: ENI,
            peers: &PEERS,
            metadata: &metadata,
        }),
        posture: ALLOWLISTED,
        wc: &manifest,
        others: std::slice::from_ref(&other),
    });
    // A bind that never opened the FIFO releases the writer here.
    let reader = release(&fifo);
    let (lock_during_ownership_check, changed, fed) =
        writer
            .join()
            .unwrap_or((Err(ErrorKind::Other), false, false));
    drop(reader);

    let ended = match result {
        Ok(_) => Ended::Bound,
        Err(BindError::Changed) => Ended::Changed,
        Err(other) => Ended::Other(format!("{other:?}")),
    };
    let judged = Judged {
        ended,
        flushes: binder
            .kernel
            .runs
            .borrow()
            .iter()
            .filter(|run| run.contains("neigh flush"))
            .count(),
        solicits: binder.kernel.solicits.borrow().clone(),
        lock_at_resolution: lock_at_resolution.take(),
        no_driver_write: untouched(&binder),
        recorded: mappings_path(&fixture.state_dir()).exists(),
        driver: observed(&fixture, ENI_BDF).0,
    };
    let premises = Premises {
        record_names_another_device,
        before,
        lock_during_ownership_check,
        changed_then_fed: (changed, fed),
    };
    drop(binder);
    drop(fixture);
    (premises, judged)
}

/// A bind that refused at the recheck: `Changed`, no neighbor change, no driver write, no record.
fn refused_before_the_next_hops(driver: Option<&str>) -> Judged {
    Judged {
        ended: Ended::Changed,
        flushes: 0,
        solicits: Vec::new(),
        lock_at_resolution: None,
        no_driver_write: true,
        recorded: false,
        driver: driver.map(str::to_owned),
    }
}

/// The ENI's `driver` link goes away while the ownership check, under the ENI's device lock, waits on
/// another owner's record. The ENI is no longer on `ena`, so the bind refuses with `Changed` before it
/// resolves a next hop: no flush of the stale gateway entry, no solicitation, no driver write, no record.
/// The same holds whether the other owner recorded an ENI or a controller.
#[test]
fn an_eni_that_left_ena_before_the_next_hops_refuses_with_no_neighbor_change() {
    for fed in [Fed::Eni, Fed::Controller] {
        let (premises, judged) = bind_while(Change::DriverLinkRemoved, fed);
        assert_eq!(
            premises,
            premises_formed(),
            "premise ({fed:?}): the change lands under the ENI's device lock, between the first check and the next hops"
        );
        assert_eq!(
            judged,
            refused_before_the_next_hops(None),
            "({fed:?}) the next hops resolve only while the ENI is still on ena; a bind whose ENI left ena refuses with Changed and no neighbor flush, solicitation, driver write or record"
        );
    }
}

/// The ENI's network device is renamed while the ownership check, under the ENI's device lock, waits on
/// another owner's record. The recorded network device no longer names the ENI's function, so the bind
/// refuses with `Changed` before it resolves a next hop. The same holds whether the other owner recorded
/// an ENI or a controller.
#[test]
fn an_eni_whose_network_device_no_longer_names_it_refuses_with_no_neighbor_change() {
    for fed in [Fed::Eni, Fed::Controller] {
        let (premises, judged) = bind_while(Change::NetdevRenamed, fed);
        assert_eq!(
            premises,
            premises_formed(),
            "premise ({fed:?}): the change lands under the ENI's device lock, between the first check and the next hops"
        );
        assert_eq!(
            judged,
            refused_before_the_next_hops(Some("ena")),
            "({fed:?}) the next hops resolve only while the ENI's network device still names its function; a bind whose network device was renamed refuses with Changed and no neighbor flush, solicitation, driver write or record"
        );
    }
}

/// The control: the same steps with no change to the host. The bind flushes the stale gateway entry and
/// solicits the gateway while the ENI's device lock is held, records the ENI and moves it to `vfio-pci`.
#[test]
fn an_unchanged_eni_resolves_its_next_hops_under_its_lock_and_binds() {
    let (premises, judged) = bind_while(Change::Nothing, Fed::Eni);
    assert_eq!(
        premises,
        premises_formed(),
        "premise: the ownership check waits under the ENI's device lock and reads a record of another device"
    );
    assert_eq!(
        judged,
        Judged {
            ended: Ended::Bound,
            flushes: 1,
            solicits: vec![format!("{GATEWAY} dev {ENI_NETDEV}")],
            lock_at_resolution: Some(Err(ErrorKind::WouldBlock)),
            no_driver_write: false,
            recorded: true,
            driver: Some("vfio-pci".to_owned()),
        },
        "with the ENI unchanged, the bind resolves its next hops under the ENI's device lock and moves the ENI to vfio-pci"
    );
}

/// The control for the first clause of `names_another_device`: a record without the device's line names
/// no other device, though it holds the ENI's address nowhere.
#[test]
fn a_record_without_the_device_line_names_no_other_device() {
    for fed in [Fed::Eni, Fed::Controller] {
        let line = fed.device_line();
        assert!(names_another_device(&format!("format=4\n{line}\n"), &line));
        assert!(!names_another_device("format=4\n", &line), "{fed:?}");
    }
}

/// The control for the second clause of `names_another_device`: a record that holds the device's line and
/// the ENI's address as well does not name another device alone.
#[test]
fn a_record_that_also_holds_the_eni_s_address_names_no_other_device() {
    for fed in [Fed::Eni, Fed::Controller] {
        let line = fed.device_line();
        assert!(
            !names_another_device(&format!("{line}\neni.bdf={ENI_BDF}\n"), &line),
            "{fed:?}"
        );
    }
}
