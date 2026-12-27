use std::cell::Cell;
use std::ffi::OsString;
use std::path::Path;

use serde_json::Value;

use super::super::cell::binding::{Check, Host, Record, controller_of};
use super::super::cell::commands::{own_euid, put};
use super::super::cell::exercise::{
    Ended, end_record, identity_serial, record_name, start_record, tenure_record,
};
use super::super::cell::inputs::{Base, Reader};
use super::super::cell::owner::Opened;
use super::super::cell::record::{IDENTITY, identity};
use super::super::cell::replace::{Report, changed};
use super::super::cell::sim::{CYCLE, RUN, Sim};
use super::super::cell::state;
use super::super::cell::units::{Live, Stopped, Units};
use super::authority::{ATTACHMENT, INSTANCE, VOLUME, ZONE, based};
use super::owner::Tenured;
use super::owner_reach_tests::{alone, bound, reach_of, rebound};
use super::owner_tests::{Run, entry, rig, shape, shard_record, tenured_by};
use super::replace::{ROOT_BYTES, root_within};
use super::root::{Node, Step, overwritten, stepped_by};
use super::status::last;
use super::zone::{
    Disks, OTHER, Ran, Reports, SIBLING, Seams, Sources, bounds, directory, holds, looped_by, run,
    stood,
};
use crate::bind::authority_tests::Setup;
use crate::bind::{DeviceKind, NvmeBinding};
use crate::failover::attachments::InstanceId;
use crate::failover::records::{Reach, VolumeId, VolumeState};
use crate::failover::report::{Ended as End, Metadata, Phase, VolumeEntry};
use crate::failover::restart::LocalSource;
use crate::failover::zone_loop::directory::DiskEntry;
use crate::failover::zone_loop::tests::observe;
use crate::host::link::Status;
use crate::storage::owner_fixture::TestPlatform;

const KINDS: [DeviceKind; 2] = [DeviceKind::Nvme, DeviceKind::Hdd];
const SECOND: &str = "vol-0fedcba9876543210";
const NODE: &str = "nvme1n1";
const DWELL_US: u64 = 300_000_000;

pub(crate) fn moved(lock: &crate::bind::OwnerLock, second: &str) {
    let second = VolumeId::new(second).unwrap();
    let (mut client, (shard, host, _)) = crate::soak::gated_client(lock).unwrap();
    let before = stood(&mut client, shard, (None, second)).unwrap();
    let record = before.record;
    let lost = record.active;
    let own = (lost.as_str(), record.generation.get());
    let parked = VolumeEntry {
        metadata: Some(Metadata::BlankDevice),
        ..observe::entry(own.0, shard.get(), own.1, record.attempts)
    };
    let status = Status {
        entry: Some(parked),
        ended: Some(End::Refused),
        ..Status::idle(shard, lost, crate::host::link::tests::run(1), Phase::Parked)
    };
    let instance = InstanceId::new("i-0123456789abcdef0").unwrap();
    let listed = (host, instance, &[7; 32]);
    let disk = DiskEntry {
        host,
        volume: second,
        reach: record.reach,
        units: 1 << 20,
    };
    let zone = directory((shard, before.layout), listed, disk).unwrap();
    let period = (&status, Reports::Period);
    let mut sources = Sources::new(listed, period, &[lost, second], 0).unwrap();
    let now = Cell::new(1);
    let timed: (&dyn Fn() -> Option<u64>, &dyn Fn(u64)) =
        (&|| Some(now.get()), &|us| now.set(now.get() + us));
    let bounds = bounds("us-east-1a", Path::new("/")).unwrap();
    run(client, (bounds, &zone), &mut sources, lost, timed).unwrap();
    let (mut client, _) = crate::soak::gated_client(lock).unwrap();
    let after = stood(&mut client, shard, (Some(lost), second)).unwrap();
    assert_eq!(
        (after.record.active, after.state),
        (second, VolumeState::Retired)
    );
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
}

impl Cycle {
    fn new(kind: DeviceKind) -> Self {
        let mut mapped = entry(kind);
        if kind == DeviceKind::Nvme {
            mapped.serial = "AWS1F2E3D4C5B6A7980".to_owned();
        }
        let setup = bound(&mapped);
        let host = setup.host().shown_instance_and_boot().unwrap();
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
        let cycle = Self {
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
        rebound(&self.setup, &self.mapped);
        let run = Run {
            publish,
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
            ("SEED", "7"),
            ("KEYS", "8"),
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

    fn looped(&mut self, given: &[(&str, &str)]) -> (i32, Option<Value>) {
        let identity = Some(self.host.clone());
        let now = Cell::new(1_000);
        self.commanded(given, |var, disks| {
            let seams = Seams {
                identity,
                root: &|_, _| Ok(vec![0; ROOT_BYTES]),
                clock: &|| Some(now.get()),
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

fn refused_on(cycle: &Cycle, medium: Medium) -> Tenured {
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
        let parked = refused_on(&cycle, medium);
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
        let interval = [0, 1].map(|at| row["boottime_us"][at].as_u64().unwrap());
        assert!(interval[1] - interval[0] > DWELL_US, "{row}");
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
fn a_report_that_no_longer_comes_and_a_damaged_root_move_nothing_through_the_dwell() {
    if !hosted() {
        return;
    }
    let _live = crate::bind::fixture::Live::enter();
    for kind in KINDS {
        let _supplied = crate::storage::device::assume_supplies(kind);
        let cycle = |medium: Option<Medium>| {
            let cycle = Cycle::new(kind);
            let arena = shape().arena(TestPlatform::heap(4096));
            let (mut disk, _) = rig(&arena);
            let served = cycle.started(1, &mut disk, &put);
            assert_eq!(served.open, Opened::Cold, "{served:?}");
            let read = last(&cycle.setup.state, &cycle.base, 1).unwrap();
            assert_eq!(
                read.phase,
                Phase::Serving,
                "premise: the last status of the owner"
            );
            if let Some(medium) = medium {
                refused_on(&cycle, medium);
            }
            cycle
        };
        let replacing = ("EVENT", "replace");
        let one = (Reports::WORD, "one");
        type Row<'r> = (Option<Medium>, &'r [(&'r str, &'r str)], bool);
        let rows: [Row<'_>; 4] = [
            (None, &[one], true),
            (None, &[], true),
            (Some(Medium::Blank), &[replacing, one], false),
            (Some(Medium::Damaged), &[replacing], false),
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
    }
}

#[test]
fn a_run_with_no_whole_survey_or_a_called_stand_in_is_a_failed_row() {
    let ran = |whole, called: &[&'static str]| Ran {
        surveys: 43,
        whole,
        discarded: 0,
        boot_us: (0, DWELL_US),
        called: called.to_vec(),
    };
    let rows = [
        (ran(36, &[]), true, true, false, true),
        (ran(0, &[]), true, true, false, false),
        (ran(36, &["attach"]), true, true, false, false),
        (ran(36, &[]), true, false, true, false),
        (ran(43, &[]), false, false, true, true),
        (ran(30, &[]), false, false, true, false),
        (ran(0, &[]), false, false, true, false),
        (ran(43, &[]), false, true, false, false),
        (ran(43, &["detach"]), false, false, true, false),
    ];
    for (ran, replacing, moved, kept, passes) in rows {
        assert_eq!(
            holds(&ran, replacing, (moved, kept), 30),
            passes,
            "{ran:?} {replacing}"
        );
    }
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
                root: &|_, _| panic!("a refused loop reads no disk"),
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

#[test]
fn a_volume_s_kept_root_area_is_zeroed_whole_and_comes_back_whole_with_its_records() {
    if !hosted() {
        return;
    }
    let _live = crate::bind::fixture::Live::enter();
    let kind = DeviceKind::Hdd;
    let _supplied = crate::storage::device::assume_supplies(kind);
    let mut cycle = Cycle::new(kind);
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut disk, _) = rig(&arena);
    cycle.started(1, &mut disk, &put);
    let node = cycle.setup.state.with_extension("node");
    let mut whole = disk.media.borrow()[..2 * ROOT_BYTES].to_vec();
    (whole[ROOT_BYTES - 1], whole[ROOT_BYTES]) = (0x5a, 0xa5);
    std::fs::write(&node, &whole).unwrap();
    let own = cycle.mapped.clone();
    let first = [
        (VOLUME, own.volume.as_str()),
        ("SERIAL", own.serial.as_str()),
    ];
    let stepped = |cycle: &mut Cycle, step, given: &[(&str, &str)]| {
        let identity = Some(cycle.host.clone());
        cycle.commanded(given, |var, disks| {
            let node = Node {
                identity,
                read: &|_, limit| root_within(&node, limit),
                write: &|_, area, limit| overwritten(&node, area, limit),
            };
            let (host, mut out) = (Host::system(), Vec::new());
            let caller = (own_euid(), (0, &host));
            let idle = |_: &Base| Units0(Vec::new());
            stepped_by(step, var, caller, idle, (disks, &node), &mut out)
        })
    };
    assert_eq!(
        stepped(&mut cycle, Step::Return, &first),
        2,
        "no change stands"
    );
    assert_eq!(stepped(&mut cycle, Step::Blank, &first), 0);
    let blank = std::fs::read(&node).unwrap();
    assert!(blank[..ROOT_BYTES].iter().all(|byte| *byte == 0));
    assert!(
        blank[ROOT_BYTES..] == whole[ROOT_BYTES..],
        "bytes behind the root area"
    );
    assert_eq!(
        stepped(&mut cycle, Step::Blank, &first),
        2,
        "an area is kept once"
    );

    disk.media.borrow_mut()[..ROOT_BYTES].copy_from_slice(&blank[..ROOT_BYTES]);
    let parked = cycle.started(2, &mut disk, &put);
    assert_eq!(parked.code, "MetadataOutcome::BlankDevice", "{parked:?}");
    let (exit, row) = cycle.looped(&[("EVENT", "replace")]);
    assert_eq!(exit, 0, "{row:?}");
    assert_eq!(row.unwrap()["root"]["zeroed"], true);
    assert_eq!(
        stepped(&mut cycle, Step::Return, &first),
        2,
        "the successor's start is the last"
    );
    let open = state::read(&cycle.setup.state, "cell-open.1")
        .unwrap()
        .unwrap();
    let cold = open.replace("\"ordinal\":1", "\"ordinal\":3");
    for (kind, line) in [
        (
            "start",
            start_record(&cycle.base, 3, &cycle.host.1, (1, None, None), true),
        ),
        ("open", cold),
        ("end", end_record(&cycle.base, 3, Ended::Clean)),
    ] {
        cycle.publish(&record_name(kind, 3), &line);
    }
    assert_eq!(stepped(&mut cycle, Step::Return, &first), 0);
    assert!(std::fs::read(&node).unwrap() == whole, "the volume's bytes");
    let local = LocalSource::local(&cycle.setup.lock).unwrap();
    assert_eq!(local.binding().volume, own.volume);
    let assigned = cycle.setup.lock.verified_assignment().unwrap();
    assert_eq!(assigned.fields().volume, own.volume);
}
