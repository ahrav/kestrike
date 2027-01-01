use std::cell::Cell;
use std::ffi::OsString;
use std::path::Path;

use serde_json::Value;

use super::super::cell::binding::{Check, Host, Record, controller_of};
use super::super::cell::commands::{own_euid, put};
use super::super::cell::exercise::{
    Ended, Exercise, end_record, identity_serial, opening, record_name, start_record, tenure_record,
};
use super::super::cell::inputs::{Base, Reader};
use super::super::cell::owner::Opened;
use super::super::cell::record::{IDENTITY, identity};
use super::super::cell::replace::{INTENT, Intent, Report, Side, changed, intent_record, recorded};
use super::super::cell::rules::{Arm, Event};
use super::super::cell::sim::{CYCLE, RUN, Sim};
use super::super::cell::state;
use super::super::cell::units::{Live, Stopped, Units};
use super::authority::{ATTACHMENT, INSTANCE, VOLUME, ZONE, based};
use super::owner::Tenured;
use super::owner_reach_tests::{alone, bound, reach_of, rebound};
use super::owner_tests::{Run, entry, rig, shape, shard_record, tenured_by};
use super::replace::ROOT_BYTES;
use super::root::{Node, Nodes, Raw, Step, direct, stepped_by};
use super::status::last;
use super::zone::{
    Called, Disks, OTHER, Ran, Reports, SIBLING, Seams, Sources, Watched, attached, bounds,
    directory, holds, looped_by, run, sealed_entry, stood,
};
use crate::bind::authority_tests::Setup;
use crate::bind::{DeviceKind, FreshRecords, NvmeBinding};
use crate::failover::attachments::{ControlPlane, InstanceId};
use crate::failover::loss::Provider;
use crate::failover::records::{Reach, ShardRecord, VolumeId};
use crate::failover::report::{Ended as End, Metadata, Phase, VolumeEntry};
use crate::failover::restart::LocalSource;
use crate::failover::zone_loop::directory::DiskEntry;
use crate::failover::zone_loop::sources::{Attacher, RequestSink};
use crate::failover::zone_loop::tests::observe;
use crate::host::link::Status;
use crate::storage::owner_fixture::TestPlatform;

const KINDS: [DeviceKind; 2] = [DeviceKind::Nvme, DeviceKind::Hdd];
const SECOND: &str = "vol-0fedcba9876543210";
const NODE: &str = "nvme1n1";
const SEED: &str = "7449363237465751553";
const KEYS: &str = "12";
const DWELL_US: u64 = 300_000_000;
const FIRST_US: u64 = 1_000;
const TICK_US: u64 = 10_000_000;

fn parked_at(record: &ShardRecord, lost: VolumeId) -> Status {
    let (shard, generation) = (record.shard, record.generation.get());
    let entry = observe::entry(lost.as_str(), shard.get(), generation, record.attempts);
    Status {
        entry: Some(VolumeEntry {
            metadata: Some(Metadata::BlankDevice),
            ..entry
        }),
        ended: Some(End::Refused),
        ..Status::idle(shard, lost, crate::host::link::tests::run(1), Phase::Parked)
    }
}

type Tampers<'t> = &'t dyn Fn(&mut Sources);

fn ran_over(lock: &crate::bind::OwnerLock, second: &str, tamper: Tampers<'_>) -> Ran {
    let second = VolumeId::new(second).unwrap();
    let (mut client, (shard, host, _)) = crate::soak::gated_client(lock).unwrap();
    let before = stood(&mut client, shard, (None, second)).unwrap();
    let (record, lost) = (before.record, before.record.active);
    let entry = sealed_entry(&parked_at(&record, lost)).unwrap();
    let instance = InstanceId::new("i-0123456789abcdef0").unwrap();
    let listed = (host, instance, &[7; 32]);
    let units = 1 << 20;
    let disk = DiskEntry {
        host,
        volume: second,
        reach: record.reach,
        units,
    };
    let zone = directory((shard, before.layout), listed, disk).unwrap();
    let volumes = attached(record.reach, (lost, units), (second, units));
    let mut sources = Sources::new(listed, (entry, Reports::Period), &volumes, 0).unwrap();
    tamper(&mut sources);
    let now = Cell::new(1);
    let timed: (&dyn Fn() -> Option<u64>, &dyn Fn(u64)) =
        (&|| Some(now.get()), &|us| now.set(now.get() + us));
    let bounds = bounds("us-east-1a", Path::new("/")).unwrap();
    let watched = Watched {
        before: record,
        second,
        entry,
    };
    run(client, (bounds, &zone), &mut sources, &watched, timed).unwrap()
}

pub(crate) fn moved(lock: &crate::bind::OwnerLock, second: &str) {
    let ran = ran_over(lock, second, &|_| {});
    assert!(
        holds(&ran, true, (true, false), (TICK_US, DWELL_US)),
        "{ran:?}"
    );
    let second = VolumeId::new(second).unwrap();
    let (mut client, (shard, _, _)) = crate::soak::gated_client(lock).unwrap();
    let after = stood(&mut client, shard, (None, second)).unwrap();
    assert_eq!(after.record.active, second);
}

struct Units0(Vec<Live>);

impl Units for Units0 {
    fn active(&mut self, _: &str, _: u64) -> Result<Vec<Live>, String> {
        Ok(self.0.clone())
    }

    fn stop(&mut self, unit: &str, _: u64) -> Result<Stopped, String> {
        panic!("the command stops {unit}")
    }

    fn launched_over(&mut self, _: &str, _: (u64, u64), _: u64) -> Result<(), String> {
        panic!("the command reads no unit's environment")
    }
}

struct Cycle {
    setup: Setup,
    base: Base,
    host: (String, String),
    mapped: NvmeBinding,
    second: String,
    workload: std::path::PathBuf,
    node: std::path::PathBuf,
    root: Vec<u8>,
    clock_ends_us: u64,
}

const BLANK: &str = "AWS0A0A0A0A0A0A0A0A0";

impl Cycle {
    fn new(kind: DeviceKind) -> Self {
        let mut mapped = entry(kind);
        if kind == DeviceKind::Nvme {
            mapped.serial = "AWS1F2E3D4C5B6A7980".to_owned();
        }
        let setup = bound(&mapped);
        let (_, boot) = setup.host().shown_instance_and_boot().unwrap();
        let local = LocalSource::local(&setup.lock).unwrap();
        let host = (local.binding().instance.clone(), boot);
        let workload = setup.state.with_extension("workload");
        std::fs::write(&workload, include_bytes!("../cell/fixtures/workload.json")).unwrap();
        let base = Base {
            run: RUN.to_owned(),
            cycle: CYCLE,
            device: Path::new("/dev").join(NODE),
            bytes: 1 << 30,
            limit_s: 160,
            ..based(setup.state.clone())
        };
        let second = match kind {
            DeviceKind::Nvme => "AWS0B0B0B0B0B0B0B0B0".to_owned(),
            _ => crate::bind::serial_of(SECOND).unwrap(),
        };
        let node = setup.state.with_extension("node");
        let cycle = Self {
            node,
            root: vec![0; ROOT_BYTES],
            clock_ends_us: u64::MAX,
            setup,
            base,
            host,
            mapped,
            second,
            workload,
        };
        cycle.publish(IDENTITY, &identity(&cycle.base, &cycle.mapped.serial, NODE));
        cycle
    }

    fn reach(&self) -> Reach {
        reach_of(&self.mapped)
    }

    fn publish(&self, name: &str, line: &str) {
        state::publish(&self.setup.state, name, line.as_bytes()).unwrap();
    }

    fn started(
        &self,
        ordinal: u64,
        rig: &mut Sim<'_>,
        publish: &super::owner::Publisher<'_>,
    ) -> Tenured {
        let start = start_record(&self.base, ordinal, &self.host.1, (1, None, None), true);
        self.publish(&record_name("start", ordinal), &start);
        self.publish(
            &record_name("tenure", ordinal),
            &tenure_record(&self.base, ordinal),
        );
        // The owner's entry of a gated start lodges the one record on the start's instant: this start was given
        // none. The loop asks for that record behind the start's accepted open.
        let plain = super::instants::Given::default();
        super::instants::Armed::lodged(&self.setup.state, &self.base, ordinal, &plain).unwrap();
        rebound(&self.setup, &self.mapped);
        let run = Run {
            publish,
            local: Some(FreshRecords {
                binding: super::commands::local_binding(&self.setup.lock),
                ..crate::bind::authority_tests::owner_records(&self.setup)
            }),
            ..Run::of(ordinal)
        };
        let tenured = tenured_by(rig, &mut alone(&self.mapped), &self.setup, run);
        let ended = match tenured.open {
            Opened::Refused => Ended::Failed,
            Opened::Warm | Opened::Cold => Ended::Clean,
        };
        self.publish(
            &record_name("end", ordinal),
            &end_record(&self.base, ordinal, ended),
        );
        std::fs::remove_file(self.setup.state.join("mappings")).unwrap();
        tenured
    }

    fn under_the_rig_s_pair(&mut self) {
        let laid = LocalSource::local(&self.setup.lock).unwrap();
        let pair = crate::failover::fresh::tests::local_record().pair();
        let record = super::authority::record(laid.binding().clone(), pair);
        super::authority::written(&mut self.setup.lock, &record).unwrap();
    }

    fn commanded<T>(
        &mut self,
        given: &[(&str, &str)],
        command: impl FnOnce(&dyn Fn(&str) -> Option<OsString>, &Disks<'_>) -> T,
    ) -> T {
        let aside = self.setup.state.with_extension("aside");
        std::fs::create_dir_all(&aside).unwrap();
        let elsewhere = crate::bind::OwnerLock::acquire(&aside).unwrap();
        drop(std::mem::replace(&mut self.setup.lock, elsewhere));
        let bytes = self.base.bytes.to_string();
        let texts = [&self.setup.state, &self.workload].map(|path| path.to_str().unwrap());
        let words = [
            ("RUN", RUN),
            ("CYCLE", "1"),
            ("DEVICE", "/dev/nvme1n1"),
            ("BYTES", &bytes),
            ("STATE", texts[0]),
            ("LIMIT_S", "160"),
            ("WC_MANIFEST", "/etc/kestrike/wc.json"),
            ("WORKLOAD", texts[1]),
            ("SEED", SEED),
            ("KEYS", KEYS),
            (INSTANCE, &self.host.0),
            (VOLUME, SECOND),
            (ATTACHMENT, "attach-2"),
            (ZONE, "us-east-1a"),
            (SIBLING, "run-0 4"),
        ];
        let var = |name: &str| {
            let mut stated = given.iter().chain(&words);
            let word = stated.find(|(short, _)| Reader::name(short) == name);
            word.map(|(_, word)| OsString::from(word))
        };
        let recorded = Record::sample().standing(Check::Current).unwrap().0;
        let located = |_: &str, _: &str| Ok(controller_of(&recorded, (1, 2 << 30)));
        let serial = given.iter().find(|(short, _)| *short == "SERIAL");
        let disks = Disks {
            reach: self.reach(),
            serial: serial
                .map_or(self.second.as_str(), |(_, serial)| serial)
                .to_owned(),
            located: &located,
        };
        let ran = command(&var, &disks);
        self.setup.lock = crate::bind::OwnerLock::acquire(&self.setup.state).unwrap();
        ran
    }

    fn own(&self) -> [(&'static str, String); 2] {
        [
            (VOLUME, self.mapped.volume.clone()),
            ("SERIAL", self.mapped.serial.clone()),
        ]
    }

    fn stepped(&mut self, step: Step, given: &[(&str, &str)]) -> (i32, Option<Value>) {
        let sys = self.setup.state.with_extension("sys");
        let nodes = numbered(&sys, &self.mapped.serial, &self.node);
        self.stepped_on(step, given, &nodes)
    }

    fn stepped_on(
        &mut self,
        step: Step,
        given: &[(&str, &str)],
        nodes: &Nodes,
    ) -> (i32, Option<Value>) {
        let identity = Some(self.host.clone());
        let own = self.own();
        let own = own.iter().map(|(name, word)| (*name, word.as_str()));
        let given: Vec<_> = given.iter().copied().chain(own).collect();
        self.commanded(&given, |var, disks| {
            let node = Node { identity, nodes };
            let (host, mut out) = (Host::system(), Vec::new());
            let caller = (own_euid(), (0, &host));
            let idle = |_: &Base| Units0(Vec::new());
            let exit = stepped_by(step, var, caller, idle, (disks, &node), &mut out);
            let text = String::from_utf8(out).unwrap();
            let line = text.trim().split_once(' ').map(|(_, line)| line.to_owned());
            (exit, line.map(|line| serde_json::from_str(&line).unwrap()))
        })
    }

    fn lost(&mut self, served: &Sim<'_>) {
        let record = shard_record(&self.setup);
        match self.reach() {
            Reach::Instance => {
                let intent = Intent {
                    ordinal: 2,
                    former: Side {
                        serial: self.mapped.serial.clone(),
                        generation: record.generation.get(),
                        owner: record.owner.get(),
                        attempts: record.attempts,
                    },
                    active: self.mapped.volume.clone(),
                    label: "11".repeat(16),
                    successor: BLANK.to_owned(),
                };
                self.publish(&record_name(INTENT, 2), &intent_record(&self.base, &intent));
                self.publish(IDENTITY, &identity(&self.base, BLANK, NODE));
            }
            Reach::Attached | Reach::Shared => {
                std::fs::write(&self.node, &served.media.borrow()[..2 * ROOT_BYTES]).unwrap();
                assert_eq!(self.stepped(Step::Blank, &[]).0, 0);
            }
        }
    }

    fn looped(&mut self, given: &[(&str, &str)]) -> (i32, Option<Value>) {
        let identity = Some(self.host.clone());
        let now = Cell::new(FIRST_US);
        let (root, ends) = (self.root.clone(), self.clock_ends_us);
        self.commanded(given, |var, disks| {
            let seams = Seams {
                identity,
                root: &|_, _, _| Ok(root.clone()),
                clock: &|| Some(now.get()).filter(|now| *now < ends),
                wall: &|| Some(1 << 40),
                wait: &|us| now.set(now.get() + us),
            };
            let (host, mut out) = (Host::system(), Vec::new());
            let caller = (own_euid(), (0, &host));
            let idle = |_: &Base| Units0(Vec::new());
            let exit = looped_by(var, caller, idle, disks, &seams, &mut out);
            let text = String::from_utf8(out).unwrap();
            let line = text.trim().strip_prefix("LOOP ").map(str::to_owned);
            (exit, line.map(|line| serde_json::from_str(&line).unwrap()))
        })
    }
}

pub(crate) fn numbered(sys: &Path, serial: &str, node: &Path) -> Nodes {
    let (block, device) = (
        sys.join("block").join(NODE),
        sys.join("dev/block/259:7/device"),
    );
    std::fs::create_dir_all(&block).unwrap();
    std::fs::create_dir_all(&device).unwrap();
    std::fs::write(block.join("dev"), "259:7\n").unwrap();
    std::fs::write(device.join("serial"), format!("{serial}\n")).unwrap();
    let node = node.to_owned();
    let open = move |_: &Path, write: bool| {
        let raw = direct(&node, write)?;
        assert!(!raw.block, "premise: a regular file stands in for the disk");
        Ok(Raw {
            rdev: libc::makedev(259, 7),
            block: true,
            ..raw
        })
    };
    Nodes {
        sys: sys.to_owned(),
        open: std::sync::Arc::new(open),
    }
}

fn hosted() -> bool {
    let hosted = Host::system().in_initial_pid_namespace().ok() == Some(true);
    if !hosted {
        eprintln!("skipped: the command's rows need the host's PID namespace");
    }
    hosted
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Medium {
    Blank,
    Labelled,
    Damaged,
}

fn refused_on(cycle: &mut Cycle, served: &Sim<'_>, medium: Medium) -> Tenured {
    cycle.lost(served);
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut disk, _) = rig(&arena);
    match medium {
        Medium::Blank => {}
        Medium::Labelled => {
            let other = bound(&cycle.mapped);
            let run = Run::of(1);
            let served = tenured_by(&mut disk, &mut alone(&cycle.mapped), &other, run);
            assert_eq!(served.open, Opened::Cold, "premise: {served:?}");
        }
        Medium::Damaged => disk.media.borrow_mut().fill(0x5a),
    }
    let root = disk.media.borrow()[..ROOT_BYTES].to_vec();
    let parked = cycle.started(2, &mut disk, &put);
    assert!(
        disk.media.borrow()[..ROOT_BYTES] == root,
        "a parked open writes no root"
    );
    assert_eq!(parked.open, Opened::Refused, "{parked:?}");
    parked
}

#[test]
fn a_parked_entry_moves_the_shard_once_and_the_returned_disk_takes_no_driver() {
    if !hosted() {
        return;
    }
    let _live = crate::bind::fixture::Live::enter();
    for (kind, medium) in [
        (DeviceKind::Nvme, Medium::Blank),
        (DeviceKind::Nvme, Medium::Labelled),
        (DeviceKind::Hdd, Medium::Blank),
    ] {
        let _supplied = crate::storage::device::assume_supplies(kind);
        let mut cycle = Cycle::new(kind);
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut disk, drivers) = rig(&arena);
        let served = cycle.started(1, &mut disk, &put);
        assert_eq!(served.open, Opened::Cold, "{served:?}");
        let parked = refused_on(&mut cycle, &disk, medium);
        let (read, other): (_, &[_]) = match medium {
            Medium::Labelled => ("OtherDevice", &[(OTHER, "vol-0c")]),
            Medium::Blank | Medium::Damaged => ("BlankDevice", &[]),
        };
        assert_eq!(parked.code, format!("MetadataOutcome::{read}"));
        let former = shard_record(&cycle.setup);

        let given: Vec<_> = [("EVENT", "replace")]
            .iter()
            .chain(other)
            .copied()
            .collect();
        let (exit, row) = cycle.looped(&given);
        let row = row.expect("the loop's line");
        assert_eq!(
            (exit, &row["ok"], &row["moved"]),
            (0, &true.into(), &true.into()),
            "{row}"
        );
        let next = shard_record(&cycle.setup);
        assert_eq!((next.generation.get(), next.attempts), (2, 0), "{kind:?}");
        assert_eq!((next.active.as_str(), next.owner), (SECOND, former.owner));
        assert_eq!(row["evidence"], format!("the owner's parked entry: {read}"));
        let whole = row["surveys"]["whole"].as_u64().unwrap();
        assert_eq!(row["surveys"]["made"], whole);
        let dwell = &row["dwell"];
        let read = ["parked_us", "began_us", "moved_us"].map(|at| dwell[at].as_u64().unwrap());
        assert_eq!(read[..2], [FIRST_US, FIRST_US + DWELL_US], "{row}");
        assert!(read[2] > read[1] && row["boottime_us"][1].as_u64() > Some(read[2]));
        assert_eq!(row["survey_read"], row["tenure"]["after"], "{row}");
        assert_eq!(row["survey_read"]["volume"], SECOND);
        assert_eq!(row["called"], serde_json::json!([]));

        let (dir, base) = (&cycle.setup.state, &cycle.base);
        assert_eq!(
            identity_serial(dir, base).as_deref(),
            Ok(cycle.second.as_str())
        );
        let change = changed(dir, 3, base)
            .unwrap()
            .expect("the generation record");
        assert_eq!(change.former.serial, cycle.mapped.serial);
        assert_eq!(
            (change.former.attempts, change.successor.generation),
            (2, 2)
        );
        let Report::Open {
            ordinal,
            code,
            other,
            ..
        } = change.report
        else {
            panic!("a report the harness played");
        };
        assert_eq!((ordinal, code), (2, parked.code));
        assert_eq!(other.is_some(), medium == Medium::Labelled);
        let local = LocalSource::local(&cycle.setup.lock).unwrap();
        assert_eq!(local.binding().volume, SECOND);
        let assigned = cycle.setup.lock.verified_assignment().unwrap();
        assert_eq!(assigned.fields().volume, SECOND);

        let written = disk.media.borrow().clone();
        let former = crate::failover::fresh::tests::local_record();
        super::authority::written(&mut cycle.setup.lock, &former).unwrap();
        let returned = cycle.started(3, &mut disk, &put);
        assert_eq!(
            (returned.open, returned.code.as_str()),
            (Opened::Refused, "Exit::Retired")
        );
        assert_eq!(
            drivers.get(),
            1,
            "{kind:?}: the returned disk takes no driver"
        );
        assert!(
            *disk.media.borrow() == written,
            "{kind:?}: the returned disk's bytes"
        );
    }
}

#[test]
fn a_report_that_no_longer_comes_moves_nothing_through_the_dwell_and_a_damaged_root_ends_it_ahead()
{
    if !hosted() {
        return;
    }
    let _live = crate::bind::fixture::Live::enter();
    for kind in KINDS {
        let _supplied = crate::storage::device::assume_supplies(kind);
        let cycle = |medium: Option<Medium>| {
            let mut cycle = Cycle::new(kind);
            let arena = shape().arena(TestPlatform::heap(4096));
            let (mut disk, _) = rig(&arena);
            let served = cycle.started(1, &mut disk, &put);
            assert_eq!(served.open, Opened::Cold, "{served:?}");
            let read = last(&cycle.setup.state, &cycle.base, 1).unwrap();
            assert_eq!(
                (read.0.phase, read.1),
                (Phase::Serving, true),
                "premise: the last status of the owner"
            );
            if let Some(medium) = medium {
                refused_on(&mut cycle, &disk, medium);
            }
            cycle
        };
        let replacing = ("EVENT", "replace");
        let one = (Reports::WORD, "one");
        type Row<'r> = (Option<Medium>, &'r [(&'r str, &'r str)], bool);
        let rows: [Row<'_>; 3] = [
            (None, &[one], true),
            (None, &[], true),
            (Some(Medium::Blank), &[replacing, one], false),
        ];
        for (medium, given, passes) in rows {
            let mut cycle = cycle(medium);
            let before = shard_record(&cycle.setup);
            let (exit, row) = cycle.looped(given);
            let row = row.expect("the loop's line");
            let told = format!("{kind:?} {medium:?} {given:?}: {row}");
            assert_eq!((exit == 0, row["ok"] == true), (passes, passes), "{told}");
            assert_eq!(shard_record(&cycle.setup), before, "{told}");
            assert_eq!(
                row["versions"]["before"], row["versions"]["after"],
                "{told}"
            );
            assert_eq!(
                (&row["moved"], &row["evidence"]),
                (&false.into(), &"none".into())
            );
            let sealed = row["reports"]["sealed"].as_u64().unwrap();
            assert_eq!(sealed == 1, given.contains(&one), "{told}");
            assert_eq!(
                changed(&cycle.setup.state, 3, &cycle.base),
                Ok(None),
                "{told}"
            );
            let (again, line) = cycle.looped(given);
            assert_eq!((again, line), (2, None), "one run behind a start");
        }
        let mut damaged = cycle(Some(Medium::Damaged));
        let before = shard_record(&damaged.setup);
        let status = state::read(&damaged.setup.state, "cell-status.2")
            .unwrap()
            .unwrap();
        assert!(status.contains("\"entry\":false"), "{status}");
        assert_eq!(
            damaged.looped(&[replacing]),
            (2, None),
            "a status with no entry"
        );
        assert_eq!(shard_record(&damaged.setup), before, "{kind:?}");
    }
}

fn parked_cycle(kind: DeviceKind) -> Cycle {
    let mut cycle = Cycle::new(kind);
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut disk, _) = rig(&arena);
    assert_eq!(cycle.started(1, &mut disk, &put).open, Opened::Cold);
    refused_on(&mut cycle, &disk, Medium::Blank);
    cycle
}

fn unlaid(cycle: &Cycle, what: &str) {
    let (dir, base) = (&cycle.setup.state, &cycle.base);
    assert_eq!(changed(dir, 3, base), Ok(None), "{what}");
    let named = identity_serial(dir, base).unwrap();
    assert_ne!(named, cycle.second, "{what}");
    let local = LocalSource::local(&cycle.setup.lock).unwrap();
    assert_ne!(local.binding().volume, SECOND, "{what}");
    let assigned = cycle.setup.lock.verified_assignment().unwrap();
    assert_ne!(assigned.fields().volume, SECOND, "{what}");
}

#[test]
fn a_moved_shard_under_a_failed_row_or_a_cut_run_lays_no_record_and_ends_the_cycle() {
    if !hosted() {
        return;
    }
    let _live = crate::bind::fixture::Live::enter();
    for kind in KINDS {
        let _supplied = crate::storage::device::assume_supplies(kind);
        let mut cycle = parked_cycle(kind);
        let (exit, row) = cycle.looped(&[]);
        let row = row.expect("the loop's line");
        assert_eq!(
            (exit, &row["ok"], &row["moved"]),
            (1, &false.into(), &true.into()),
            "a move that the command did not ask: {row}"
        );
        let stands = state::read(&cycle.setup.state, "cell-loop.2").unwrap();
        assert_eq!(stands, Some(format!("{row}\n")));
        unlaid(&cycle, "a failed row");

        let mut cycle = parked_cycle(kind);
        let before = shard_record(&cycle.setup);
        cycle.clock_ends_us = FIRST_US + DWELL_US + 1;
        assert_eq!(
            cycle.looped(&[("EVENT", "replace")]),
            (1, None),
            "a run cut behind its claim"
        );
        cycle.clock_ends_us = u64::MAX;
        for event in [&[("EVENT", "replace")][..], &[]] {
            assert_eq!(
                cycle.looped(event),
                (2, None),
                "a receipt stands: {event:?}"
            );
        }
        assert_eq!(shard_record(&cycle.setup), before, "{kind:?}");
        unlaid(&cycle, "a cut run");
    }
}

type Spoils<'s> = &'s dyn Fn(&mut Cycle);

#[test]
fn a_loop_is_refused_ahead_of_its_run_where_its_directory_or_its_disk_does_not_admit_it() {
    if !hosted() {
        return;
    }
    let _live = crate::bind::fixture::Live::enter();
    let gone = |name: &'static str| {
        move |cycle: &mut Cycle| std::fs::remove_file(cycle.setup.state.join(name)).unwrap()
    };
    let staged = |name: &'static str| {
        move |cycle: &mut Cycle| std::fs::create_dir(cycle.setup.state.join(name)).unwrap()
    };
    let unended = |cycle: &mut Cycle| {
        let line = state::read(&cycle.setup.state, "cell-status.2")
            .unwrap()
            .unwrap();
        let periodic = line.replace("\"ended\":true", "\"ended\":false");
        assert_ne!(periodic, line, "premise: the parked owner's last status");
        cycle.publish("cell-status.2", &periodic);
    };
    let shared: [(&str, Spoils<'_>); 8] = [
        ("a host key that another user can read", &|cycle| {
            use std::os::unix::fs::PermissionsExt;
            let key = cycle.setup.state.join(crate::bind::HOST_KEY_NAME);
            std::fs::set_permissions(key, std::fs::Permissions::from_mode(0o644)).unwrap();
        }),
        ("a byte on the second disk", &|cycle| {
            cycle.root[ROOT_BYTES - 1] = 1
        }),
        ("a short read", &|cycle| cycle.root.truncate(ROOT_BYTES - 1)),
        ("the former disk again", &|cycle| {
            cycle.second = cycle.mapped.serial.clone()
        }),
        ("a device not handed back", &|cycle| {
            rebound(&cycle.setup, &cycle.mapped)
        }),
        ("a staged assignment", &staged("assignment.tmp")),
        ("a staged local record", &staged("authority.tmp")),
        ("an end record beside a periodic status", &unended),
    ];
    let own: [(DeviceKind, &str, Spoils<'_>); 5] = [
        (DeviceKind::Nvme, "no intent", &gone("cell-intent.2")),
        (DeviceKind::Nvme, "an intent of another tenure", &|cycle| {
            let line = state::read(&cycle.setup.state, "cell-intent.2")
                .unwrap()
                .unwrap();
            let other = line.replace("\"generation\":1", "\"generation\":2");
            assert_ne!(other, line);
            cycle.publish("cell-intent.2", &other);
        }),
        (DeviceKind::Hdd, "no root record", &gone("cell-root.1")),
        (DeviceKind::Hdd, "a cut root record", &|cycle| {
            cycle.publish("cell-root.1", "{}\n")
        }),
        (
            DeviceKind::Hdd,
            "a start record gone",
            &gone("cell-start.2"),
        ),
    ];
    let shared =
        (KINDS.iter()).flat_map(|kind| shared.iter().map(|&(what, spoil)| (*kind, what, spoil)));
    for (kind, what, spoil) in shared.chain(own) {
        let _supplied = crate::storage::device::assume_supplies(kind);
        let mut cycle = parked_cycle(kind);
        spoil(&mut cycle);
        let before = shard_record(&cycle.setup);
        assert_eq!(
            cycle.looped(&[("EVENT", "replace")]),
            (2, None),
            "{kind:?}: {what}"
        );
        assert_eq!(shard_record(&cycle.setup), before, "{kind:?}: {what}");
        let row = state::read(&cycle.setup.state, "cell-loop.2").unwrap();
        assert_eq!(row, None, "{kind:?}: {what}");
    }

    let _supplied = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let mut serving = Cycle::new(DeviceKind::Nvme);
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut disk, _) = rig(&arena);
    assert_eq!(serving.started(1, &mut disk, &put).open, Opened::Cold);
    serving.lost(&disk);
    let asked = serving.looped(&[("EVENT", "replace")]);
    assert_eq!(asked, (2, None), "an entry that asks for no replacement");
    let mut restarted = Cycle::new(DeviceKind::Nvme);
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut disk, _) = rig(&arena);
    for ordinal in [1, 2] {
        assert_ne!(
            restarted.started(ordinal, &mut disk, &put).open,
            Opened::Refused
        );
    }
    let state = restarted.setup.state.clone();
    let status = |name: &str| state::read(&state, name).unwrap().expect(name);
    let own = status("cell-status.2");
    restarted.publish("cell-status.2", &status("cell-status.1"));
    assert_eq!(
        restarted.looped(&[]),
        (2, None),
        "the status of an earlier start"
    );
    restarted.publish("cell-status.2", &own);
    // The loop sizes the tenure's log by what the last start was given, and that start's accepted open is in
    // its hand: a start that left no record on its instant, its armed record gone, is refused and not sized
    // as a start that was given no instant.
    let given = state.join(record_name("given", 2));
    let plain = std::fs::read(&given).unwrap();
    std::fs::remove_file(&given).unwrap();
    assert_eq!(
        restarted.looped(&[]),
        (2, None),
        "a last start that left no record on its instant"
    );
    state::publish(&state, &record_name("given", 2), &plain).unwrap();
    assert_eq!(
        restarted.looped(&[]).0,
        0,
        "premise: the last start's own status"
    );

    let mut killed = parked_cycle(DeviceKind::Nvme);
    unended(&mut killed);
    gone("cell-end.2")(&mut killed);
    let (exit, row) = killed.looped(&[("EVENT", "replace")]);
    assert_eq!((exit, &row.unwrap()["last_status"]), (0, &false.into()));
}

#[test]
fn a_row_fails_without_the_dwell_the_successor_s_survey_or_a_quiet_stand_in() {
    let good = Ran {
        surveys: 43,
        whole: 43,
        parked_us: Some(20 * TICK_US),
        began_us: Some(20 * TICK_US + DWELL_US),
        moved_us: Some(24 * TICK_US + DWELL_US),
        ..Ran::default()
    };
    let ran = |change: &dyn Fn(&mut Ran)| {
        let mut ran = good.clone();
        change(&mut ran);
        ran
    };
    let rows = [
        (
            "a move behind the dwell",
            ran(&|_| {}),
            true,
            (true, false),
            true,
        ),
        (
            "a move begun one microsecond early",
            ran(&|ran| ran.began_us = Some(20 * TICK_US + DWELL_US - 1)),
            true,
            (true, false),
            false,
        ),
        (
            "a move begun ahead of the parked entry",
            ran(&|ran| ran.began_us = Some(0)),
            true,
            (true, false),
            false,
        ),
        (
            "no survey that read the parked entry",
            ran(&|ran| ran.parked_us = None),
            true,
            (true, false),
            false,
        ),
        (
            "no survey that read the successor",
            ran(&|ran| ran.moved_us = None),
            true,
            (true, false),
            false,
        ),
        (
            "a store that stands",
            ran(&|_| {}),
            true,
            (false, true),
            false,
        ),
        (
            "a called stand-in",
            ran(&|ran| ran.called = vec!["attach"]),
            true,
            (true, false),
            false,
        ),
        (
            "no move asked and none made",
            ran(&|_| {}),
            false,
            (false, true),
            true,
        ),
        (
            "one whole survey more than the dwell's",
            ran(&|ran| ran.whole = 31),
            false,
            (false, true),
            true,
        ),
        (
            "the dwell's whole surveys alone",
            ran(&|ran| ran.whole = 30),
            false,
            (false, true),
            false,
        ),
        (
            "a discarded act",
            ran(&|ran| ran.discarded = 1),
            false,
            (false, true),
            false,
        ),
        (
            "a version that moved",
            ran(&|_| {}),
            false,
            (false, false),
            false,
        ),
        (
            "a move that nothing asked",
            ran(&|_| {}),
            false,
            (true, false),
            false,
        ),
        (
            "a called stand-in beside a store that stands",
            ran(&|ran| ran.called = vec!["admits"]),
            false,
            (false, true),
            false,
        ),
    ];
    for (what, ran, replacing, stood, passes) in rows {
        let held = holds(&ran, replacing, stood, (TICK_US, DWELL_US));
        assert_eq!(held, passes, "{what}");
    }
}

#[test]
fn a_survey_is_whole_only_where_the_loop_holds_the_owner_s_entry_and_both_listings() {
    let _live = crate::bind::fixture::Live::enter();
    let kind = DeviceKind::Nvme;
    let _supplied = crate::storage::device::assume_supplies(kind);
    let cycle = Cycle::new(kind);
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut disk, _) = rig(&arena);
    assert_eq!(cycle.started(1, &mut disk, &put).open, Opened::Cold);
    let instance = InstanceId::new("i-0123456789abcdef0").unwrap();
    let record = shard_record(&cycle.setup);
    let entry = sealed_entry(&parked_at(&record, record.active)).unwrap();
    let other = VolumeEntry {
        metadata: None,
        ..entry
    };
    let sources = |key: [u8; 32], entry| {
        let listed = (record.owner, instance, &key);
        Sources::new(listed, (entry, Reports::Period), &[], 0).unwrap()
    };
    let rows: [(&str, Tampers<'_>); 3] = [
        ("a report under another key", &|held| {
            *held = sources([8; 32], entry)
        }),
        ("another entry", &|held| *held = sources([7; 32], other)),
        ("no listing", &|held| {
            held.zone = crate::failover::standbys::Zone(2)
        }),
    ];
    for (what, tamper) in rows {
        let ran = ran_over(&cycle.setup.lock, SECOND, tamper);
        assert_eq!(
            (ran.surveys, ran.whole, ran.parked_us),
            (43, 0, None),
            "{what}: {ran:?}"
        );
        assert!(
            !holds(&ran, false, (false, true), (TICK_US, DWELL_US)),
            "{what}"
        );
        assert_eq!(shard_record(&cycle.setup), record, "{what}");
    }
}

#[test]
fn a_survey_names_the_successor_by_its_volume_generation_owner_and_no_attempt() {
    use crate::failover::records::Host;
    use crate::net::ownership::ShardGeneration;
    let before = crate::storage::store_tests::record();
    let second = VolumeId::new(SECOND).unwrap();
    let entry = sealed_entry(&parked_at(&before, before.active)).unwrap();
    let watched = Watched {
        before,
        second,
        entry,
    };
    let next = before.generation.get() + 1;
    let after = ShardRecord {
        active: second,
        generation: ShardGeneration::new(next).unwrap(),
        attempts: 0,
        ..before
    };
    assert!(watched.succeeded(&after));
    let other = Host::new(before.owner.get() + 1).unwrap();
    let rows = [
        (
            "the lost volume",
            ShardRecord {
                active: before.active,
                ..after
            },
        ),
        (
            "the former's generation",
            ShardRecord {
                generation: before.generation,
                ..after
            },
        ),
        (
            "a later generation",
            ShardRecord {
                generation: ShardGeneration::new(next + 1).unwrap(),
                ..after
            },
        ),
        (
            "another owner",
            ShardRecord {
                owner: other,
                ..after
            },
        ),
        (
            "an owner that opened already",
            ShardRecord {
                attempts: 1,
                ..after
            },
        ),
    ];
    for (what, read) in rows {
        assert!(!watched.succeeded(&read), "{what}");
    }
}

#[test]
fn each_call_of_a_stand_in_is_noted() {
    let (volume, instance) = (
        VolumeId::new(SECOND).unwrap(),
        InstanceId::new("i-0123456789abcdef0").unwrap(),
    );
    let layout = crate::failover::sim::layout();
    let mut called = Called::default();
    called.attach(volume, instance);
    assert!(called.attachments(&volume).is_err());
    assert!(called.create("token", layout).is_err());
    assert!(called.admits(&layout).is_ok());
    assert!(called.settle("token", layout).is_err());
    assert!(called.read_volume(volume).is_err());
    called.deliver(
        crate::failover::sim::host(1),
        &[0; crate::failover::planned::REQUEST_LEN],
    );
    let calls = [
        "attach",
        "attachments",
        "create",
        "admits",
        "settle",
        "read_volume",
        "deliver",
    ];
    assert_eq!(called.calls(), calls);
}

#[test]
fn a_loop_beside_a_live_owner_is_refused_ahead_of_the_store_s_open() {
    if !hosted() {
        return;
    }
    let _live = crate::bind::fixture::Live::enter();
    let kind = DeviceKind::Nvme;
    let _supplied = crate::storage::device::assume_supplies(kind);
    let mut cycle = Cycle::new(kind);
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut disk, _) = rig(&arena);
    cycle.started(1, &mut disk, &put);
    let state = cycle.setup.state.clone();
    let store = state.join(crate::soak::STORE_DIR);
    let away = state.with_extension("store");
    std::fs::rename(&store, &away).unwrap();
    let live = Live {
        unit: format!("{RUN}-1-1"),
        state: Some("active".to_owned()),
        named: true,
    };
    let identity = Some(cycle.host.clone());
    for (units, held) in [(vec![live], false), (Vec::new(), true)] {
        let exit = cycle.commanded(&[], |var, disks| {
            let owner = held.then(|| crate::bind::OwnerLock::acquire(&state).unwrap());
            let seams = Seams {
                identity: identity.clone(),
                root: &|_, _, _| panic!("a refused loop reads no disk"),
                clock: &|| panic!("a refused loop reads no clock"),
                wall: &|| panic!("a refused loop reads no clock"),
                wait: &|_| panic!("a refused loop waits for nothing"),
            };
            let (host, mut out) = (Host::system(), Vec::new());
            let caller = (own_euid(), (0, &host));
            let exit = looped_by(var, caller, |_| Units0(units), disks, &seams, &mut out);
            assert!(out.is_empty(), "no line");
            drop(owner);
            exit
        });
        assert_eq!(exit, 2, "held {held}");
        assert!(!store.exists(), "a refused loop makes no store");
    }
}

fn dir_of(cycle: &Cycle, name: &str) -> std::path::PathBuf {
    cycle.setup.state.with_extension(name)
}

fn whole_cycle(kind: DeviceKind) {
    if !hosted() {
        return;
    }
    let _live = crate::bind::fixture::Live::enter();
    let _supplied = crate::storage::device::assume_supplies(kind);
    let mut cycle = Cycle::new(kind);
    let arenas = [(); 3].map(|()| shape().arena(TestPlatform::heap(4096)));
    let [(mut disk, drivers), (mut blank, _), (mut second, _)] =
        [0, 1, 2].map(|at| rig(&arenas[at]));
    assert_eq!(cycle.started(1, &mut disk, &put).open, Opened::Cold);
    let (node, own) = (cycle.node.clone(), cycle.mapped.clone());
    let mut whole = disk.media.borrow()[..2 * ROOT_BYTES].to_vec();
    (whole[ROOT_BYTES - 1], whole[ROOT_BYTES]) = (0x5a, 0xa5);
    std::fs::write(&node, &whole).unwrap();
    let bytes = || std::fs::read(&node).unwrap();
    assert_eq!(
        cycle.stepped(Step::Return, &[]),
        (2, None),
        "no change stands"
    );
    if kind == DeviceKind::Hdd {
        let nodes = numbered(&dir_of(&cycle, "other"), "vol0c", &node);
        let other = [("SERIAL", "vol0c")];
        let refused = cycle.stepped_on(Step::Blank, &other, &nodes);
        assert_eq!(
            refused,
            (2, None),
            "another disk than the identity record's"
        );
        let staged = cycle.setup.state.join("cell-root.1.tmp");
        std::fs::create_dir(&staged).unwrap();
        assert_eq!(
            cycle.stepped(Step::Blank, &[]),
            (2, None),
            "a staged record"
        );
        std::fs::remove_dir(&staged).unwrap();
        assert!(bytes() == whole, "a refused blank writes nothing");
        let (exit, row) = cycle.stepped(Step::Blank, &[]);
        assert_eq!((exit, &row.unwrap()["zeroed"]), (0, &true.into()));
        let zeroed = bytes();
        assert!(zeroed[..ROOT_BYTES].iter().all(|byte| *byte == 0));
        assert!(
            zeroed[ROOT_BYTES..] == whole[ROOT_BYTES..],
            "bytes behind the root area"
        );
        std::fs::write(&node, &whole).unwrap();
        assert_eq!(
            cycle.stepped(Step::Blank, &[]),
            (2, None),
            "an area is kept once"
        );
        assert!(bytes() == whole, "a refused blank writes nothing");
        std::fs::write(&node, &zeroed).unwrap();
        blank.media.borrow_mut()[ROOT_BYTES..2 * ROOT_BYTES].copy_from_slice(&zeroed[ROOT_BYTES..]);
    } else {
        assert_eq!(cycle.stepped(Step::Blank, &[]), (2, None), "a local disk");
        cycle.lost(&disk);
    }
    let parked = cycle.started(2, &mut blank, &put);
    assert_eq!(parked.code, "MetadataOutcome::BlankDevice", "{parked:?}");
    let (exit, row) = cycle.looped(&[("EVENT", "replace")]);
    let row = row.expect("the loop's line");
    assert_eq!(exit, 0, "{row}");
    let root = &row["root"];
    assert_eq!(root.is_null(), kind == DeviceKind::Nvme, "{row}");
    assert_eq!(root.get("zeroed"), None, "{row}");
    assert_eq!(
        cycle.stepped(Step::Return, &[]),
        (2, None),
        "a parked start is the last"
    );

    let (dir, base) = (cycle.setup.state.clone(), cycle.base.clone());
    let read = |ordinal| {
        opening(&dir, ordinal, &base)
            .unwrap()
            .expect("the open record")
            .0
    };
    cycle.mapped = NvmeBinding {
        serial: cycle.second.clone(),
        volume: SECOND.to_owned(),
        ..own.clone()
    };
    cycle.under_the_rig_s_pair();
    let served = cycle.started(3, &mut second, &put);
    assert_eq!(served.open, Opened::Cold, "{served:?}");
    cycle.mapped = own.clone();
    let opened = read(3);
    let tenure = (Some(2), Some((2 << 32) | 2));
    assert_eq!((opened.generation, opened.session), tenure);
    let exercise = Exercise {
        base: base.clone(),
        workload: cycle.workload.clone(),
        seed: SEED.parse().unwrap(),
        keys: KEYS.parse().unwrap(),
        event: Event::Replace,
        arm: Arm::Event,
        peer: None,
        boundary: None,
    };
    assert_eq!(recorded(&exercise, 3, &opened), Ok(Some(true)));

    let stands = |cycle: &Cycle| {
        let assigned = cycle.setup.lock.verified_assignment().unwrap();
        let local = LocalSource::local(&cycle.setup.lock).unwrap();
        (
            assigned.fields().volume.clone(),
            local.binding().volume.clone(),
        )
    };
    let back = bytes();
    let refused = |cycle: &mut Cycle, given: &[(&str, &str)], what: &str| {
        let seen = std::fs::read(&cycle.node).unwrap();
        assert_eq!(cycle.stepped(Step::Return, given), (2, None), "{what}");
        assert!(
            std::fs::read(&cycle.node).unwrap() == seen,
            "{what}: the disk's bytes"
        );
        let named = (SECOND.to_owned(), SECOND.to_owned());
        assert_eq!(stands(cycle), named, "{what}: the second disk's records");
    };
    let swapped = |cycle: &mut Cycle, name: &str, from: &str, to: &str| {
        let line = state::read(&dir, name).unwrap().expect(name);
        let other = line.replace(from, to);
        assert_ne!(other, line, "premise: {name} holds {from}");
        cycle.publish(name, &other);
        refused(cycle, &[], &format!("{name} with {to}"));
        cycle.publish(name, &line);
    };
    swapped(
        &mut cycle,
        "cell-open.3",
        "\"generation\":2",
        "\"generation\":1",
    );
    swapped(&mut cycle, "cell-loop.2", "\"ok\":true", "\"ok\":false");
    if kind == DeviceKind::Nvme {
        refused(&mut cycle, &[(VOLUME, "vol-0c")], "another cache name");
    } else {
        let mut used = back.clone();
        used[ROOT_BYTES - 1] = 1;
        std::fs::write(&node, &used).unwrap();
        refused(&mut cycle, &[], "a root area that is not blank");
        std::fs::write(&node, &back).unwrap();
        let line = state::read(&dir, "cell-root.1").unwrap().unwrap();
        std::fs::remove_file(dir.join("cell-root.1")).unwrap();
        cycle.publish(
            "cell-root.2",
            &line.replace("\"ordinal\":1", "\"ordinal\":2"),
        );
        refused(&mut cycle, &[], "a root record of another start");
        std::fs::remove_file(dir.join("cell-root.2")).unwrap();
        refused(&mut cycle, &[], "no root record");
        cycle.publish("cell-root.1", &line);
    }

    assert_eq!(cycle.stepped(Step::Return, &[]).0, 0);
    let named = (own.volume.clone(), own.volume.clone());
    assert_eq!(stands(&cycle), named, "the former disk's records");
    let expected = if kind == DeviceKind::Hdd {
        &whole
    } else {
        &back
    };
    assert!(bytes() == *expected, "{kind:?}: the former disk's bytes");
    let (before, media) = (shard_record(&cycle.setup), disk.media.borrow().clone());
    cycle.under_the_rig_s_pair();
    let returned = cycle.started(4, &mut disk, &put);
    assert_eq!(
        (returned.open, returned.code.as_str()),
        (Opened::Refused, "Exit::Retired")
    );
    let returned = read(4);
    assert_eq!((returned.generation, returned.session), tenure);
    assert_eq!(
        drivers.get(),
        1,
        "{kind:?}: the returned disk takes no driver"
    );
    assert!(
        *disk.media.borrow() == media,
        "{kind:?}: the returned disk's bytes"
    );
    assert_eq!(shard_record(&cycle.setup), before, "{kind:?}");
}

#[test]
fn a_local_disk_s_whole_cycle_ends_at_the_former_disk_s_refusal() {
    whole_cycle(DeviceKind::Nvme);
}

#[test]
fn a_volume_s_whole_cycle_zeroes_its_root_area_and_brings_it_back() {
    whole_cycle(DeviceKind::Hdd);
}
