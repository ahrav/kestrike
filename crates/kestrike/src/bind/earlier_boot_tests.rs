use std::cell::RefCell;
use std::collections::VecDeque;
use std::fs;
use std::io;
use std::net::Ipv4Addr;
use std::panic::{AssertUnwindSafe, catch_unwind, panic_any};
use std::rc::Rc;
use std::sync::Mutex;
use std::time::Instant;

use super::binder::{
    BindError, BindRequest, Binder, EarlierBoot, EarlierRecord, EniRequest, OtherRecord, Released,
    VFIO, mappings_path,
};
use super::binder_tests::{
    ALLOWLISTED, LATER_BOOT, PEERS, kernel_logs, new_binder, observed, put_back, rebooted, request,
    stale_gateway, untouched,
};
use super::eni::EniError;
use super::fixture::{
    BDF, BOOT, ENI_BDF, FakeKernel, FakeMetadata, Fixture, StandInOverflow, VOLUME, owner_dir,
    record_at,
};
use super::identity::{IdentityError, UNUSED_TRIES};
use super::kind::{DeviceKind, DeviceRequest};
use super::kind_tests::admitted;
use super::lock::{DeviceLock, OwnerLock};
use super::mappings::{Mappings, MappingsError};
use super::metadata::{Answered, Metadata};
use super::record_step::{RecordStep, SCRIPT, Scripted, scripted_run};
use super::replay_control;
use super::unused_again_tests::{
    Listing, RINGS, Step, WALK, listing_tries, second_readings, under,
};
use super::wc::WcManifest;

const THIRD_BOOT: &str = "6f2a9a1c-0000-4000-8000-000000000003";
const OTHER_VOLUME: &str = "vol-0fedcba9876543210";
const OTHER_ENI: &str = "eni-0fedcba9876543210";
const OTHER_SERIAL: &str = "AWS1F2E3D4C5B6A7980";
const UNBIND: &str = "nvme/unbind=0000:00:1f.0";
const EMPTY_BDF: &str = "0000:00:1d.0";
const OTHER_INSTANCE: &str = "i-0fedcba9876543210";
const IDENTITY: &str = "devices/virtual/dmi/id/board_asset_tag";
const WRITE: [RecordStep; 7] = [
    RecordStep::Create,
    RecordStep::Write,
    RecordStep::FileSync,
    RecordStep::Link,
    RecordStep::Rename,
    RecordStep::DirectoryOpen,
    RecordStep::DirectorySync,
];
const BEHIND_RENAME: usize = 5;

#[derive(Debug, PartialEq, Eq)]
struct Cut(String);

fn boot_id(fixture: &Fixture, boot: &str) {
    fixture.file("proc/sys/kernel/random/boot_id", &format!("{boot}\n"));
}

fn drivers(fixture: &Fixture) -> [Option<String>; 2] {
    [BDF, ENI_BDF].map(|bdf| observed(fixture, bdf).0)
}

fn kernel_drivers() -> [Option<String>; 2] {
    [Some("nvme".to_owned()), Some("ena".to_owned())]
}

fn record(binder: &Binder<FakeKernel>) -> Option<Vec<u8>> {
    fs::read(mappings_path(&binder.state_dir)).ok()
}

fn recorded_boot(binder: &Binder<FakeKernel>) -> Option<String> {
    recorded(binder).map(|(boot, _)| boot)
}

fn recorded(binder: &Binder<FakeKernel>) -> Option<(String, String)> {
    let read = Mappings::read(&mappings_path(&binder.state_dir)).ok()?;
    let bdf = read.first_bdf().to_owned();
    Some((read.boot, bdf))
}

fn standing(boot: &str, bdf: &str) -> Option<(String, String)> {
    Some((boot.to_owned(), bdf.to_owned()))
}

fn changed(binder: &Binder<FakeKernel>, change: impl FnOnce(&mut Mappings)) {
    let path = mappings_path(&binder.state_dir);
    let mut record = Mappings::read(&path).expect("premise: the record of the earlier boot reads");
    change(&mut record);
    fs::remove_file(&path).unwrap();
    record.write(&path).unwrap();
}

fn recorded_at(binder: &Binder<FakeKernel>, bdf: &str) -> Vec<u8> {
    changed(binder, |moved| {
        let recorded = moved.nvme.as_mut();
        recorded.expect("premise: the record names the volume").bdf = bdf.to_owned();
    });
    record(binder).expect("premise: the record of the earlier boot stands")
}

fn earlier(
    binder: &Binder<FakeKernel>,
    request: &BindRequest<'_>,
) -> Result<(String, Mappings), BindError> {
    binder.bind_earlier(request).0
}

fn named(boot: &str, at: &str) -> OtherRecord {
    let (boot, at) = (boot.to_owned(), at.to_owned());
    OtherRecord::Named { boot, at }
}

fn volume<'r>(device: DeviceRequest<'r>, wc: &'r WcManifest) -> BindRequest<'r> {
    BindRequest {
        device: Some(device),
        eni: None,
        posture: ALLOWLISTED,
        wc,
        others: &[],
    }
}

fn cut(phase: &'static str, binder: &Binder<FakeKernel>, request: &BindRequest<'_>) {
    let ahead = replay_control::ahead_of(phase, move || panic_any(Cut(phase.to_owned())));
    let ended = catch_unwind(AssertUnwindSafe(|| earlier(binder, request)));
    drop(ahead);
    let payload = ended.expect_err("premise: the run ends by an unwind");
    assert_eq!(
        payload.downcast_ref::<Cut>(),
        Some(&Cut(phase.to_owned())),
        "premise: the unwind is the one ahead of {phase}"
    );
}

fn unwound(
    (step, occurrence): (RecordStep, usize),
    binder: &Binder<FakeKernel>,
    request: &BindRequest<'_>,
) {
    let name = format!("{step:?} {occurrence}");
    let (thrown, mut seen) = (name.clone(), 0);
    let observe = move |at: RecordStep| {
        seen += usize::from(at == step);
        if at == step && seen == occurrence {
            panic_any(Cut(thrown.clone()));
        }
    };
    let ended = catch_unwind(AssertUnwindSafe(|| {
        scripted_run(&[], observe, || earlier(binder, request))
    }));
    SCRIPT.with(|script| script.borrow_mut().take());
    let payload = ended.expect_err("premise: the run ends by an unwind");
    assert_eq!(
        payload.downcast_ref::<Cut>(),
        Some(&Cut(name)),
        "premise: the unwind is the one at the step"
    );
}

fn nth(step: RecordStep, occurrence: usize, errno: i32) -> Vec<(RecordStep, Scripted)> {
    let mut outcomes = vec![(step, Scripted::Pass); occurrence - 1];
    outcomes.push((step, Scripted::Errno(errno)));
    outcomes
}

fn kind_of(errno: i32) -> io::ErrorKind {
    io::Error::from_raw_os_error(errno).kind()
}

#[test]
fn a_bind_over_an_earlier_record_replaces_it_and_binds_each_kind_again() {
    for (case, fixture, device, kind, serial) in admitted() {
        let binder = new_binder(&fixture);
        let manifest = Fixture::manifest_of(&binder.host);
        let request = volume(device, &manifest);
        binder.bind(&request).expect(case);
        let stale = record(&binder).expect(case);
        binder.release(&[]).expect(case);
        put_back(&binder, &stale);
        boot_id(&fixture, LATER_BOOT);
        assert_eq!(
            observed(&fixture, BDF).0.as_deref(),
            Some("nvme"),
            "{case}, premise: the reboot left the controller on nvme"
        );
        let (cleared, mappings) = earlier(&binder, &request).expect(case);
        let named = mappings.nvme.as_ref();
        assert_eq!(
            (
                cleared.as_str(),
                mappings.boot.as_str(),
                named.map(|nvme| (nvme.kind, nvme.serial.as_str())),
                observed(&fixture, BDF).0.as_deref(),
                recorded_boot(&binder).as_deref(),
            ),
            (
                BOOT,
                LATER_BOOT,
                Some((kind, serial)),
                Some(VFIO),
                Some(LATER_BOOT)
            ),
            "{case}"
        );
        let published = Mappings::read(&mappings_path(&binder.state_dir)).expect(case);
        let named = published.nvme.as_ref();
        assert_eq!(
            named.map(|nvme| (nvme.kind, nvme.serial.as_str(), nvme.bdf.as_str())),
            Some((kind, serial, BDF)),
            "{case}: the published record names the controller the call bound"
        );
    }
}

#[test]
fn a_bind_over_an_earlier_record_binds_the_eni_the_record_names() {
    for devices in [(false, true), (true, true)] {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        rebooted(&fixture, &binder, devices);
        let (metadata, manifest) = (FakeMetadata::new(), Fixture::manifest_of(&binder.host));
        let request = request(devices.0, devices.1, &metadata, &manifest, &[]);
        let (cleared, mappings) = earlier(&binder, &request).expect("the bind over the record");
        let nvme = devices.0.then(|| VFIO.to_owned());
        assert_eq!(
            (cleared.as_str(), mappings.boot.as_str(), drivers(&fixture)),
            (
                BOOT,
                LATER_BOOT,
                [nvme.or(Some("nvme".into())), Some(VFIO.to_owned())]
            ),
            "{devices:?}"
        );
        assert_eq!(
            (mappings.nvme.is_some(), mappings.eni.is_some()),
            devices,
            "{devices:?}"
        );
        let published =
            Mappings::read(&mappings_path(&binder.state_dir)).expect("the published record");
        let (volume, eni) = (published.nvme.as_ref(), published.eni.as_ref());
        assert_eq!(
            (
                published.boot.as_str(),
                volume.map(|nvme| (nvme.volume.as_str(), nvme.bdf.as_str())),
                eni.map(|bound| (bound.eni.id.as_str(), bound.eni.bdf.as_str())),
            ),
            (
                LATER_BOOT,
                devices.0.then_some((VOLUME, BDF)),
                Some((super::fixture::ENI, ENI_BDF)),
            ),
            "{devices:?}: the published record names the devices the call bound"
        );
    }
}

#[test]
fn a_record_of_the_running_boot_stays_and_its_devices_stay_bound() {
    for devices in [(true, false), (false, true), (true, true)] {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        let (metadata, manifest) = (FakeMetadata::new(), Fixture::manifest_of(&binder.host));
        let request = request(devices.0, devices.1, &metadata, &manifest, &[]);
        binder
            .bind(&request)
            .expect("premise: the bind of this boot");
        let before = (record(&binder), kernel_logs(&binder), drivers(&fixture));
        let refused = earlier(&binder, &request);
        assert!(
            matches!(
                refused,
                Err(BindError::EarlierRecord(EarlierRecord::ThisBoot))
            ),
            "{devices:?}: {refused:?}"
        );
        assert_eq!(
            (record(&binder), kernel_logs(&binder), drivers(&fixture)),
            before,
            "{devices:?}: the record, the kernel's logs and the drivers"
        );
        assert_eq!(recorded_boot(&binder).as_deref(), Some(BOOT), "{devices:?}");
    }
}

#[test]
fn a_record_of_other_devices_stays_and_nothing_binds() {
    let metadata = FakeMetadata::new();
    let eni = |id| EniRequest {
        id,
        peers: &PEERS,
        metadata: &metadata,
    };
    let ebs = |volume| DeviceRequest {
        kind: DeviceKind::Ebs,
        volume,
        serial: None,
    };
    let hdd = DeviceRequest {
        kind: DeviceKind::Hdd,
        ..ebs(VOLUME)
    };
    let stated = DeviceRequest {
        serial: Some(OTHER_SERIAL),
        ..ebs(VOLUME)
    };
    type Devices<'r> = (Option<DeviceRequest<'r>>, Option<EniRequest<'r>>);
    let cases: [(&str, (bool, bool), Devices<'_>); 8] = [
        (
            "another volume",
            (true, false),
            (Some(ebs(OTHER_VOLUME)), None),
        ),
        ("another kind", (true, false), (Some(hdd), None)),
        ("another serial", (true, false), (Some(stated), None)),
        ("another ENI", (false, true), (None, Some(eni(OTHER_ENI)))),
        (
            "an ENI the record lacks",
            (true, false),
            (Some(ebs(VOLUME)), Some(eni(super::fixture::ENI))),
        ),
        (
            "a volume the record lacks",
            (false, true),
            (Some(ebs(VOLUME)), Some(eni(super::fixture::ENI))),
        ),
        (
            "no ENI beside a record of one",
            (true, true),
            (Some(ebs(VOLUME)), None),
        ),
        (
            "no volume beside a record of one",
            (true, true),
            (None, Some(eni(super::fixture::ENI))),
        ),
    ];
    for (case, recorded, (device, eni)) in cases {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        let stale = rebooted(&fixture, &binder, recorded);
        let manifest = Fixture::manifest_of(&binder.host);
        let logs = kernel_logs(&binder);
        let refused = earlier(
            &binder,
            &BindRequest {
                device,
                eni,
                posture: ALLOWLISTED,
                wc: &manifest,
                others: &[],
            },
        );
        assert!(
            matches!(
                refused,
                Err(BindError::EarlierRecord(EarlierRecord::Devices))
            ),
            "{case}: {refused:?}"
        );
        assert_eq!(
            (record(&binder), kernel_logs(&binder), drivers(&fixture)),
            (Some(stale), logs, kernel_drivers()),
            "{case}: the record, the kernel's logs and the drivers"
        );
    }
}

#[test]
fn a_directory_with_no_record_binds_nothing() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let (metadata, manifest) = (FakeMetadata::new(), Fixture::manifest_of(&binder.host));
    let refused = earlier(&binder, &request(true, true, &metadata, &manifest, &[]));
    assert!(
        matches!(&refused, Err(BindError::Mappings(MappingsError::Io(error)))
            if error.kind() == io::ErrorKind::NotFound),
        "{refused:?}"
    );
    assert!(untouched(&binder), "{:?}", binder.kernel.writes.borrow());
    assert_eq!(
        (record(&binder), drivers(&fixture)),
        (None, kernel_drivers())
    );
}

#[test]
fn a_bind_over_an_earlier_record_refuses_a_controller_that_another_owner_s_record_names() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let stale = rebooted(&fixture, &binder, (true, false));
    let other = fixture.root.join("owner-2");
    owner_dir(&other).unwrap();
    record_at(mappings_path(&other), &stale).unwrap();
    let manifest = Fixture::manifest_of(&binder.host);
    let others = [other.clone()];
    let beside = BindRequest {
        others: &others,
        ..volume(DeviceRequest::ebs(VOLUME), &manifest)
    };
    let writes = binder.kernel.writes.borrow().len();
    let refused = earlier(&binder, &beside);
    assert!(
        matches!(&refused, Err(BindError::OtherOwner { bdf, state_dir, record })
            if bdf == BDF && *state_dir == other && *record == named(BOOT, BDF)),
        "{refused:?}"
    );
    assert_eq!(
        (
            record(&binder),
            binder.kernel.writes.borrow().len(),
            drivers(&fixture)
        ),
        (Some(stale), writes, kernel_drivers()),
        "the record stands byte for byte, with no driver write"
    );
    fs::remove_file(mappings_path(&other)).unwrap();
    let (cleared, _) = earlier(&binder, &beside).expect("beside a directory with no record");
    assert_eq!(cleared, BOOT);
}

#[test]
fn a_bind_refused_ahead_of_its_record_keeps_the_earlier_record_and_the_next_call_binds() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let stale = rebooted(&fixture, &binder, (true, false));
    let manifest = Fixture::manifest_of(&binder.host);
    let mut other = manifest.clone();
    other.kernel = "6.1.0-other".to_owned();
    let refused = earlier(&binder, &volume(DeviceRequest::ebs(VOLUME), &other));
    assert!(matches!(refused, Err(BindError::Wc(_))), "{refused:?}");
    assert_eq!(
        (record(&binder), drivers(&fixture)),
        (Some(stale), kernel_drivers()),
        "the record stands byte for byte"
    );
    let next = earlier(&binder, &volume(DeviceRequest::ebs(VOLUME), &manifest));
    let (cleared, mappings) = next.expect("the next call binds over the kept record");
    assert_eq!(
        (cleared.as_str(), mappings.boot.as_str()),
        (BOOT, LATER_BOOT)
    );
}

#[test]
fn a_bind_refused_behind_its_record_leaves_the_earlier_record_and_the_next_call_binds() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    rebooted(&fixture, &binder, (true, false));
    let path = mappings_path(&binder.state_dir);
    let before = Mappings::read(&path).expect("premise: the record of the earlier boot reads");
    let manifest = Fixture::manifest_of(&binder.host);
    let request = volume(DeviceRequest::ebs(VOLUME), &manifest);
    binder.kernel.fail.replace(Some(UNBIND));
    let refused = earlier(&binder, &request);
    assert!(
        matches!(refused, Err(BindError::Step { step: "unbind", .. })),
        "{refused:?}"
    );
    assert!(
        binder.kernel.fail.borrow().is_none(),
        "premise: the fault fired"
    );
    assert_eq!(
        (Mappings::read(&path).ok(), drivers(&fixture)),
        (Some(before), kernel_drivers()),
        "the record decodes to the one the call read"
    );
    let (cleared, mappings) = earlier(&binder, &request).expect("the next call binds");
    assert_eq!(
        (cleared.as_str(), mappings.boot.as_str()),
        (BOOT, LATER_BOOT)
    );
}

#[test]
fn a_refused_bind_that_kept_its_own_record_keeps_it() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    rebooted(&fixture, &binder, (true, true));
    recorded_at(&binder, EMPTY_BDF);
    let (metadata, manifest) = (FakeMetadata::new(), Fixture::manifest_of(&binder.host));
    binder.kernel.fail.replace(Some("ena/unbind=0000:00:06.0"));
    binder.kernel.ignore.replace(Some("nvme/bind"));
    let refused = earlier(&binder, &request(true, true, &metadata, &manifest, &[]));
    assert!(
        matches!(refused, Err(BindError::Unrestored(_))),
        "{refused:?}"
    );
    let kept = Mappings::read(&mappings_path(&binder.state_dir)).expect("the bind's own record");
    let addresses = (kept.nvme.as_ref()).map(|nvme| nvme.bdf.as_str());
    let addresses = (addresses, kept.eni.as_ref().map(|eni| eni.eni.bdf.as_str()));
    assert_eq!(
        (kept.boot.as_str(), addresses, drivers(&fixture)),
        (
            LATER_BOOT,
            (Some(BDF), Some(ENI_BDF)),
            [None, Some("ena".to_owned())]
        ),
        "the record names this boot and the addresses this run resolved, over a controller on no driver"
    );
    binder.kernel.ignore.replace(None);
    binder.release(&[]).expect("a release over the kept record");
    assert_eq!(
        (record(&binder), drivers(&fixture)),
        (None, kernel_drivers())
    );
}

#[test]
fn a_run_cut_ahead_of_its_bind_s_record_leaves_the_earlier_record_for_the_next_call() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let stale = rebooted(&fixture, &binder, (true, false));
    let manifest = Fixture::manifest_of(&binder.host);
    let request = volume(DeviceRequest::ebs(VOLUME), &manifest);
    cut("publish", &binder, &request);
    assert_eq!(
        (record(&binder), drivers(&fixture)),
        (Some(stale), kernel_drivers())
    );
    let (cleared, _) = earlier(&binder, &request).expect("the next call binds");
    assert_eq!(cleared, BOOT);
}

#[test]
fn a_run_cut_behind_its_bind_s_record_leaves_a_record_the_next_boot_binds_over() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    rebooted(&fixture, &binder, (true, false));
    let manifest = Fixture::manifest_of(&binder.host);
    let request = volume(DeviceRequest::ebs(VOLUME), &manifest);
    cut("secondCapture", &binder, &request);
    assert_eq!(
        (recorded_boot(&binder).as_deref(), drivers(&fixture)),
        (Some(LATER_BOOT), kernel_drivers())
    );
    boot_id(&fixture, THIRD_BOOT);
    let (cleared, mappings) = earlier(&binder, &request).expect("the next boot binds");
    assert_eq!(
        (cleared.as_str(), mappings.boot.as_str()),
        (LATER_BOOT, THIRD_BOOT)
    );
}

#[test]
fn a_failed_step_of_the_publication_leaves_a_record_of_the_earlier_boot_and_the_next_call_binds() {
    for step in WRITE {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        rebooted(&fixture, &binder, (true, false));
        let stale = recorded_at(&binder, EMPTY_BDF);
        let manifest = Fixture::manifest_of(&binder.host);
        let request = volume(DeviceRequest::ebs(VOLUME), &manifest);
        let first = nth(step, 1, libc::ENOSPC);
        let (refused, _) = scripted_run(&first, |_| {}, || earlier(&binder, &request));
        let Err(BindError::EarlierKept { error, state }) = &refused else {
            panic!("{step:?}: {refused:?}");
        };
        assert_eq!(
            (error.kind(), state.bdf.as_str(), state.driver.as_deref()),
            (kind_of(libc::ENOSPC), BDF, Some("nvme")),
            "{step:?}"
        );
        assert_eq!(
            (record(&binder), drivers(&fixture)),
            (Some(stale), kernel_drivers()),
            "{step:?}: the record byte for byte, with the address that the earlier boot recorded"
        );
        let (cleared, _) = earlier(&binder, &request).expect("the next call binds");
        assert_eq!(cleared, BOOT, "{step:?}");
    }
}

#[test]
fn a_failed_step_of_the_earlier_record_s_write_leaves_a_record_and_reports_both_causes() {
    for (index, step) in WRITE.into_iter().enumerate() {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        rebooted(&fixture, &binder, (true, false));
        recorded_at(&binder, EMPTY_BDF);
        let manifest = Fixture::manifest_of(&binder.host);
        let request = volume(DeviceRequest::ebs(VOLUME), &manifest);
        binder.kernel.fail.replace(Some(UNBIND));
        let second = nth(step, 2, libc::ENOSPC);
        let (refused, _) = scripted_run(&second, |_| {}, || earlier(&binder, &request));
        let Err(BindError::Step {
            step: "mappings",
            error: Some(error),
            state,
        }) = &refused
        else {
            panic!("{step:?}: {refused:?}");
        };
        assert_eq!(
            (error.kind(), state.bdf.as_str(), state.driver.as_deref()),
            (kind_of(libc::ENOSPC), BDF, Some("nvme")),
            "{step:?}"
        );
        assert!(
            error.to_string().contains("unbind failed"),
            "{step:?}: the bind's refusal stands in the error's text: {error}"
        );
        let replaced = index >= BEHIND_RENAME;
        let boot = if replaced { BOOT } else { LATER_BOOT };
        assert_eq!(
            (recorded(&binder), drivers(&fixture)),
            (standing(boot, BDF), kernel_drivers()),
            "{step:?}"
        );
        let next = earlier(&binder, &request);
        match replaced {
            true => assert_eq!(next.ok().map(|(cleared, _)| cleared).as_deref(), Some(BOOT)),
            false => assert!(
                matches!(next, Err(BindError::EarlierRecord(EarlierRecord::ThisBoot))),
                "{step:?}: {next:?}"
            ),
        }
    }
}

#[test]
fn a_publication_and_an_earlier_record_s_write_that_both_fail_report_both_and_keep_a_record() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    rebooted(&fixture, &binder, (true, false));
    let manifest = Fixture::manifest_of(&binder.host);
    let request = volume(DeviceRequest::ebs(VOLUME), &manifest);
    let both = [
        (RecordStep::DirectorySync, Scripted::Errno(libc::EIO)),
        (RecordStep::Create, Scripted::Pass),
        (RecordStep::Create, Scripted::Errno(libc::ENOSPC)),
    ];
    let (refused, _) = scripted_run(&both, |_| {}, || earlier(&binder, &request));
    let Err(BindError::Step {
        step: "mappings",
        error: Some(error),
        ..
    }) = &refused
    else {
        panic!("{refused:?}");
    };
    let publication = io::Error::from_raw_os_error(libc::EIO).to_string();
    assert_eq!(error.kind(), kind_of(libc::ENOSPC));
    assert!(error.to_string().contains(&publication), "{error}");
    assert_eq!(
        (recorded(&binder), drivers(&fixture)),
        (standing(LATER_BOOT, BDF), kernel_drivers())
    );
}

#[test]
fn a_publication_and_an_earlier_record_s_write_that_both_fail_ahead_of_their_rename_keep_the_earlier_record()
 {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    rebooted(&fixture, &binder, (true, false));
    let manifest = Fixture::manifest_of(&binder.host);
    let request = volume(DeviceRequest::ebs(VOLUME), &manifest);
    let both = [
        (RecordStep::Create, Scripted::Errno(libc::EIO)),
        (RecordStep::Create, Scripted::Errno(libc::ENOSPC)),
    ];
    let (refused, _) = scripted_run(&both, |_| {}, || earlier(&binder, &request));
    let kept = matches!(&refused, Err(BindError::EarlierKept { error, .. })
        if error.kind() == kind_of(libc::ENOSPC));
    assert!(kept, "{refused:?}");
    assert_eq!(
        (recorded(&binder), drivers(&fixture)),
        (standing(BOOT, BDF), kernel_drivers())
    );
    let next = earlier(&binder, &request);
    assert_eq!(next.ok().map(|(cleared, _)| cleared).as_deref(), Some(BOOT));
}

#[test]
fn an_unwind_at_each_step_of_the_publication_leaves_the_earlier_record_or_the_bind_s_own() {
    for (index, step) in WRITE.into_iter().enumerate() {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        rebooted(&fixture, &binder, (true, false));
        let stale = recorded_at(&binder, EMPTY_BDF);
        let manifest = Fixture::manifest_of(&binder.host);
        let request = volume(DeviceRequest::ebs(VOLUME), &manifest);
        unwound((step, 1), &binder, &request);
        let replaced = index >= BEHIND_RENAME;
        assert_eq!(drivers(&fixture), kernel_drivers(), "{step:?}");
        match replaced {
            true => assert_eq!(recorded(&binder), standing(LATER_BOOT, BDF), "{step:?}"),
            false => assert_eq!(record(&binder), Some(stale), "{step:?}: byte for byte"),
        }
        if replaced {
            boot_id(&fixture, THIRD_BOOT);
        }
        let (cleared, _) = earlier(&binder, &request).expect("a call binds over the record");
        assert_eq!(
            cleared,
            if replaced { LATER_BOOT } else { BOOT },
            "{step:?}"
        );
    }
}

#[test]
fn an_unwind_at_each_step_of_the_earlier_record_s_write_leaves_the_bind_s_record_or_the_earlier_boot_s()
 {
    for (index, step) in WRITE.into_iter().enumerate() {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        rebooted(&fixture, &binder, (true, false));
        recorded_at(&binder, EMPTY_BDF);
        let manifest = Fixture::manifest_of(&binder.host);
        let request = volume(DeviceRequest::ebs(VOLUME), &manifest);
        binder.kernel.fail.replace(Some(UNBIND));
        unwound((step, 2), &binder, &request);
        let replaced = index >= BEHIND_RENAME;
        let boot = if replaced { BOOT } else { LATER_BOOT };
        assert_eq!(
            (recorded(&binder), drivers(&fixture)),
            (standing(boot, BDF), kernel_drivers()),
            "{step:?}"
        );
        if !replaced {
            let refused = earlier(&binder, &request);
            assert!(
                matches!(
                    refused,
                    Err(BindError::EarlierRecord(EarlierRecord::ThisBoot))
                ),
                "{step:?}: {refused:?}"
            );
            boot_id(&fixture, THIRD_BOOT);
        }
        let (cleared, _) = earlier(&binder, &request).expect("a call binds over the record");
        assert_eq!(cleared, boot, "{step:?}");
    }
}

#[test]
fn the_earlier_record_s_write_runs_under_the_lock_of_the_device_it_names() {
    for moved in [true, false] {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        rebooted(&fixture, &binder, (true, false));
        let manifest = Fixture::manifest_of(&binder.host);
        let request = volume(DeviceRequest::ebs(VOLUME), &manifest);
        let (publication, step) = match moved {
            true => (Vec::new(), "unbind"),
            false => (nth(RecordStep::Create, 1, libc::ENOSPC), "mappings"),
        };
        binder.kernel.fail.replace(moved.then_some(UNBIND));
        let probe = Rc::new(RefCell::new(None));
        let (locks, keep) = (fixture.device_locks(), probe.clone());
        let ahead = replay_control::ahead_of("republish", move || {
            *keep.borrow_mut() = Some(DeviceLock::acquire(&locks, BDF).is_ok());
        });
        let (refused, _) = scripted_run(&publication, |_| {}, || earlier(&binder, &request));
        drop(ahead);
        let ended = match &refused {
            Err(BindError::Step { step, .. }) => *step,
            Err(BindError::EarlierKept { .. }) => "mappings",
            _ => "another end",
        };
        assert_eq!(ended, step, "{refused:?}");
        assert_eq!(
            *probe.borrow(),
            Some(false),
            "{step}: the device's lock is held at the write"
        );
        assert!(
            super::fixture::device_acquired_once_free(&fixture.device_locks(), BDF).is_ok(),
            "{step}, premise: the lock is free behind the call"
        );
    }
}

#[test]
fn device_events_in_every_try_keep_the_earlier_record_and_the_next_call_binds() {
    let fixture = Rc::new(Fixture::new(4096));
    let binder = new_binder(&fixture);
    let stale = rebooted(&fixture, &binder, (true, false));
    let manifest = Fixture::manifest_of(&binder.host);
    let request = volume(DeviceRequest::ebs(VOLUME), &manifest);
    let (steps, _) = second_readings(&fixture, u32::MAX);
    let (refused, _, _, asked) = under(steps, || binder.bind_earlier(&request));
    assert!(
        matches!(
            refused,
            Err(BindError::Identity(IdentityError::Unverifiable("loops")))
        ),
        "{refused:?}"
    );
    assert_eq!(asked, ["loops"; 3], "the tool's own tries");
    assert_eq!(
        (record(&binder), drivers(&fixture)),
        (Some(stale), kernel_drivers())
    );
    let (cleared, mappings) = earlier(&binder, &request).expect("the next call binds");
    assert_eq!(
        (cleared.as_str(), mappings.boot.as_str()),
        (BOOT, LATER_BOOT)
    );
}

#[test]
fn a_record_of_another_address_binds_the_controller_where_its_serial_stands() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    rebooted(&fixture, &binder, (true, false));
    recorded_at(&binder, EMPTY_BDF);
    assert!(
        !fixture.host.pci(EMPTY_BDF).exists(),
        "premise: the recorded address holds no device"
    );
    let manifest = Fixture::manifest_of(&binder.host);
    let request = volume(DeviceRequest::ebs(VOLUME), &manifest);
    let (cleared, mappings) = earlier(&binder, &request).expect("the bind by the serial");
    assert_eq!(
        (
            cleared.as_str(),
            mappings.nvme.as_ref().map(|nvme| nvme.bdf.as_str()),
            observed(&fixture, BDF).0.as_deref()
        ),
        (BOOT, Some(BDF), Some(VFIO))
    );
    assert_eq!(
        recorded(&binder),
        standing(LATER_BOOT, BDF),
        "the record file names this boot and the address the controller stands at"
    );
}

#[test]
fn a_detached_release_keeps_an_earlier_boot_s_record_of_each_kind_whose_controller_stands_at_another_address()
 {
    for (case, fixture, device, ..) in admitted() {
        let binder = new_binder(&fixture);
        let manifest = Fixture::manifest_of(&binder.host);
        binder.bind(&volume(device, &manifest)).expect(case);
        let stale = record(&binder).expect(case);
        binder.release(&[]).expect(case);
        put_back(&binder, &stale);
        boot_id(&fixture, LATER_BOOT);
        let stale = recorded_at(&binder, EMPTY_BDF);
        let logs = kernel_logs(&binder);
        let refused = binder.release_expecting(&[], VOLUME, true).0;
        let at_another = EarlierBoot::Serial {
            bdf: EMPTY_BDF.to_owned(),
            found: Ok(BDF.to_owned()),
        };
        assert!(
            matches!(&refused, Err(BindError::EarlierBoot(unmet)) if *unmet == at_another),
            "{case}: {refused:?}"
        );
        assert_eq!(
            (record(&binder), kernel_logs(&binder)),
            (Some(stale), logs),
            "{case}: the record and the kernel's logs"
        );
        let replaced = "AWS9F8E7D6C5B4A3210";
        fixture.file("sys/class/nvme/nvme1/serial", &format!("{replaced:<20}\n"));
        let cleared = binder.release_expecting(&[], VOLUME, true).0;
        let boot = BOOT.to_owned();
        assert!(
            matches!(&cleared, Ok(Released::Cleared { boot: of }) if *of == boot),
            "{case}, a controller of another serial in the place of the recorded one: {cleared:?}"
        );
        assert_eq!(
            (record(&binder), kernel_logs(&binder)),
            (None, logs),
            "{case}: the cleared record and the kernel's logs"
        );
    }
}

#[test]
fn a_command_with_no_serial_or_with_another_volume_id_binds_nothing_over_a_record_of_a_stated_serial()
 {
    let mut stated = 0;
    for (case, fixture, device, _, serial) in admitted() {
        if device.serial.is_none() {
            continue;
        }
        stated += 1;
        let binder = new_binder(&fixture);
        let manifest = Fixture::manifest_of(&binder.host);
        binder.bind(&volume(device, &manifest)).expect(case);
        let stale = record(&binder).expect(case);
        binder.release(&[]).expect(case);
        put_back(&binder, &stale);
        boot_id(&fixture, LATER_BOOT);
        let logs = kernel_logs(&binder);
        let unstated = DeviceRequest {
            serial: None,
            ..device
        };
        let refused = earlier(&binder, &volume(unstated, &manifest));
        assert!(
            matches!(
                refused,
                Err(BindError::EarlierRecord(EarlierRecord::Devices))
            ),
            "{case}, recorded serial {serial}: {refused:?}"
        );
        let renamed = DeviceRequest {
            volume: OTHER_VOLUME,
            ..device
        };
        let refused = earlier(&binder, &volume(renamed, &manifest));
        let devices = matches!(
            refused,
            Err(BindError::EarlierRecord(EarlierRecord::Devices))
        );
        assert!(
            devices,
            "{case}, {serial} under another volume ID: {refused:?}"
        );
        assert_eq!(
            (
                record(&binder),
                kernel_logs(&binder),
                observed(&fixture, BDF).0.as_deref()
            ),
            (Some(stale), logs, Some("nvme")),
            "{case}"
        );
    }
    assert_eq!(stated, 2, "premise: the rows of a stated serial");
}

#[test]
fn a_record_of_one_hdd_row_binds_nothing_for_a_command_of_the_other_row_under_the_same_serial_text()
{
    type Row = (&'static str, u16, Option<&'static str>);
    const SERIAL: &str = "vol0123456789abcdef0";
    let direct: Row = ("Amazon EC2 NVMe Instance Storage", 0xcd02, Some(SERIAL));
    let ebs: Row = ("Amazon Elastic Block Store", 0x8061, None);
    for (case, recorded, later) in [
        ("the direct disk, then the EBS controller", direct, ebs),
        ("the EBS controller, then the direct disk", ebs, direct),
    ] {
        let fixture = Fixture::new(4096);
        let retype = |(model, device, _): Row| {
            fixture.file("sys/class/nvme/nvme1/model", &format!("{model:<40}\n"));
            let id = format!("0x{device:04x}\n");
            fixture.file(&format!("sys/bus/pci/devices/{BDF}/device"), &id);
        };
        let hdd = |(_, _, serial): Row| DeviceRequest {
            kind: DeviceKind::Hdd,
            volume: VOLUME,
            serial,
        };
        retype(recorded);
        let binder = new_binder(&fixture);
        let manifest = Fixture::manifest_of(&binder.host);
        let first = binder.bind(&volume(hdd(recorded), &manifest));
        first.expect("premise: the controller carries the serial under the recorded row");
        let stale = record(&binder).expect(case);
        binder.release(&[]).expect(case);
        put_back(&binder, &stale);
        boot_id(&fixture, LATER_BOOT);
        retype(later);
        let logs = kernel_logs(&binder);
        let refused = earlier(&binder, &volume(hdd(later), &manifest));
        assert!(
            matches!(
                refused,
                Err(BindError::EarlierRecord(EarlierRecord::Devices))
            ),
            "{case}: {refused:?}"
        );
        assert_eq!(
            (
                record(&binder),
                kernel_logs(&binder),
                observed(&fixture, BDF).0.as_deref()
            ),
            (Some(stale), logs, Some("nvme")),
            "{case}"
        );
    }
}

#[test]
fn a_record_that_group_or_others_can_write_binds_nothing_and_stays() {
    use std::os::unix::fs::PermissionsExt;
    for mode in [0o620, 0o602, 0o666] {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        let stale = rebooted(&fixture, &binder, (true, false));
        let path = mappings_path(&binder.state_dir);
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
        let manifest = Fixture::manifest_of(&binder.host);
        let request = volume(DeviceRequest::ebs(VOLUME), &manifest);
        let logs = kernel_logs(&binder);
        let refused = earlier(&binder, &request);
        assert!(
            matches!(&refused, Err(BindError::Mappings(MappingsError::Io(error)))
                if error.kind() == io::ErrorKind::InvalidData),
            "{mode:o}: {refused:?}"
        );
        let standing = fs::metadata(&path).unwrap().permissions().mode() & 0o7777;
        assert_eq!(
            (
                record(&binder),
                standing,
                kernel_logs(&binder),
                drivers(&fixture)
            ),
            (Some(stale), mode, logs, kernel_drivers()),
            "{mode:o}: the record, its mode, the kernel's logs and the drivers"
        );
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        let (cleared, _) =
            earlier(&binder, &request).expect("a record that its owner alone writes");
        assert_eq!(cleared, BOOT, "{mode:o}");
    }
}

#[test]
fn a_record_whose_owner_reads_as_the_overflow_user_binds_nothing_and_stays() {
    use std::os::unix::fs::MetadataExt;
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let stale = rebooted(&fixture, &binder, (true, false));
    let manifest = Fixture::manifest_of(&binder.host);
    let request = volume(DeviceRequest::ebs(VOLUME), &manifest);
    let logs = kernel_logs(&binder);
    let owner = fs::metadata(mappings_path(&binder.state_dir))
        .unwrap()
        .uid();
    let stand_in = Rc::new(RefCell::new(None));
    let (keep, held) = (stand_in.clone(), fixture.root.clone());
    let ahead = replay_control::ahead_of("readRecord", move || {
        *keep.borrow_mut() = Some(StandInOverflow::holding(&held, &format!("{owner}\n")));
    });
    let refused = earlier(&binder, &request);
    drop(ahead);
    assert!(
        stand_in.borrow_mut().take().is_some(),
        "premise: from the record's read on, the record's owner is the overflow user"
    );
    assert!(
        matches!(&refused, Err(BindError::Mappings(MappingsError::Io(error)))
            if error.kind() == io::ErrorKind::InvalidData),
        "{refused:?}"
    );
    assert_eq!(
        (record(&binder), kernel_logs(&binder), drivers(&fixture)),
        (Some(stale), logs, kernel_drivers()),
        "the record, the kernel's logs and the drivers"
    );
    let (cleared, _) = earlier(&binder, &request).expect("a record of an owner the rule trusts");
    assert_eq!(cleared, BOOT);
}

#[test]
fn a_record_of_another_instance_a_boot_id_of_another_form_and_an_unread_host_bind_nothing() {
    type Arrange = fn(&Fixture, &Binder<FakeKernel>);
    type Refused = fn(&BindError) -> bool;
    let form: Refused = |error| matches!(error, BindError::EarlierBoot(EarlierBoot::BootId));
    let host: Refused = |error| matches!(error, BindError::Host);
    let cases: [(&str, Arrange, Refused); 5] = [
        (
            "a record of another instance",
            |_, binder| changed(binder, |record| record.instance = OTHER_INSTANCE.to_owned()),
            |error| matches!(error, BindError::Mappings(MappingsError::Instance)),
        ),
        (
            "a recorded boot ID in capitals",
            |_, binder| changed(binder, |record| record.boot = BOOT.to_uppercase()),
            form,
        ),
        (
            "a boot ID of the host one digit short",
            |fixture, _| boot_id(fixture, &LATER_BOOT[1..]),
            form,
        ),
        (
            "an unread boot ID of the host",
            |fixture, _| {
                fs::remove_file(fixture.host.proc.join("sys/kernel/random/boot_id")).unwrap()
            },
            host,
        ),
        (
            "an unread instance ID of the host",
            |fixture, _| fs::remove_file(fixture.host.sys.join(IDENTITY)).unwrap(),
            host,
        ),
    ];
    assert!(
        Fixture::new(4096).host.sys.join(IDENTITY).exists(),
        "premise: the fixture's host shows its instance ID there"
    );
    for (case, arrange, refused_as) in cases {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        rebooted(&fixture, &binder, (true, false));
        arrange(&fixture, &binder);
        let (stale, logs) = (record(&binder), kernel_logs(&binder));
        let manifest = Fixture::manifest_of(&binder.host);
        let refused = earlier(&binder, &volume(DeviceRequest::ebs(VOLUME), &manifest));
        assert!(
            matches!(&refused, Err(error) if refused_as(error)),
            "{case}: {refused:?}"
        );
        assert_eq!(
            (record(&binder), kernel_logs(&binder), drivers(&fixture)),
            (stale, logs, kernel_drivers()),
            "{case}: the record, the kernel's logs and the drivers"
        );
    }
}

fn toward<'r>(
    volume: bool,
    peers: &'r [Ipv4Addr],
    metadata: &'r dyn Metadata,
    wc: &'r WcManifest,
) -> BindRequest<'r> {
    BindRequest {
        device: volume.then_some(DeviceRequest::ebs(VOLUME)),
        eni: Some(EniRequest {
            id: super::fixture::ENI,
            peers,
            metadata,
        }),
        posture: ALLOWLISTED,
        wc,
        others: &[],
    }
}

fn bound_drivers(volume: bool) -> [Option<String>; 2] {
    let nvme = if volume { VFIO } else { "nvme" };
    [nvme, VFIO].map(|driver| Some(driver.to_owned()))
}

#[test]
fn a_command_that_leaves_a_recorded_peer_out_binds_and_records_its_own_peers_alone() {
    for volume in [false, true] {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        rebooted(&fixture, &binder, (volume, true));
        let peers = || {
            let read = Mappings::read(&mappings_path(&binder.state_dir)).unwrap();
            let hops = read.eni.unwrap().next_hops;
            hops.into_iter().map(|(peer, _)| peer).collect::<Vec<_>>()
        };
        assert_eq!(peers(), PEERS, "premise: the earlier record names both");
        let (metadata, manifest) = (FakeMetadata::new(), Fixture::manifest_of(&binder.host));
        let request = toward(volume, &PEERS[..1], &metadata, &manifest);
        earlier(&binder, &request).expect("the bind toward one of the two");
        assert_eq!(
            (peers(), drivers(&fixture)),
            (PEERS[..1].to_vec(), bound_drivers(volume)),
            "volume: {volume}"
        );
    }
}

/// One run, with each line that it tells of left-out peers beside whether the earlier record still stands as it stood
/// at the run's start: the bind's own record names none of them, so a line that came behind it would be lost with a
/// run that a kill ends between the two.
fn telling(
    binder: &Binder<FakeKernel>,
    request: &BindRequest<'_>,
) -> (Result<(), String>, Vec<(String, bool)>) {
    let (ahead, mut lines) = (record(binder), Vec::new());
    let (bound, ..) = binder.bind_earlier_told(request, &mut |left_out| {
        lines.push((left_out.to_string(), record(binder) == ahead));
    });
    let answer = bound.map(drop).map_err(|refusal| refusal.to_string());
    (answer, lines)
}

fn left_out(peers: &str) -> Vec<(String, bool)> {
    let line = "eni: the record of the earlier boot names peers that this command leaves out: ";
    vec![(format!("{line}{peers}"), true)]
}

#[test]
fn a_run_names_every_left_out_peer_once_ahead_of_its_own_record_whether_it_binds_or_refuses() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    rebooted(&fixture, &binder, (false, true));
    let more = [Ipv4Addr::new(10, 0, 1, 8), Ipv4Addr::new(10, 0, 2, 9)];
    changed(&binder, |record| {
        let hops = &mut record.eni.as_mut().unwrap().next_hops;
        let repeated = [(more[0], hops[0].1), hops[1], hops[0], (more[1], hops[1].1)];
        hops.extend(repeated);
    });
    stale_gateway(&fixture);
    let (metadata, manifest) = (FakeMetadata::new(), Fixture::manifest_of(&binder.host));
    let ran = |peers: &[Ipv4Addr]| telling(&binder, &toward(false, peers, &metadata, &manifest));
    let silent = || Err("Eni(NextHop(10.0.1.1))".to_owned());
    let added = Ipv4Addr::new(10, 0, 2, 8);
    assert_eq!(
        ran(&[more[1], PEERS[1], added, PEERS[0], more[0]]),
        (silent(), vec![]),
        "a peer that the command adds is none that it leaves out"
    );
    assert_eq!(
        ran(&PEERS[1..]),
        (silent(), left_out("10.0.1.9, 10.0.1.8, 10.0.2.9")),
        "a run that refuses"
    );
    let held = OwnerLock::acquire(&binder.state_dir).unwrap();
    let (refused, lines) = ran(&PEERS[..1]);
    assert!(refused.is_err_and(|refusal| refusal.starts_with("Lock(")));
    assert_eq!(lines, [], "a run that ends ahead of its read of the record");
    drop(held);
    assert_eq!(
        ran(&PEERS[..1]),
        (Ok(()), left_out("10.0.2.7, 10.0.1.8, 10.0.2.9")),
        "a run that binds"
    );
    let (refused, lines) = ran(&PEERS[1..]);
    assert_eq!(
        (refused, lines),
        (Err("EarlierRecord(ThisBoot)".to_owned()), vec![]),
        "a run over the record of that bind"
    );
}

const LISTING: &str = "network/interfaces/macs/";
const TOKEN: &str = "api/token";

/// The fixture's metadata, whose request for one path fails once, behind a count of answered ones. A new session is
/// the path [`TOKEN`].
struct Failing {
    inner: FakeMetadata,
    fault: Mutex<Option<(&'static str, u32, io::Error)>>,
}

impl Failing {
    fn new(path: &'static str, ahead: u32, error: io::Error) -> Self {
        Self {
            inner: FakeMetadata::new(),
            fault: Mutex::new(Some((path, ahead, error))),
        }
    }

    fn asked(&self, path: &str) -> io::Result<()> {
        let mut fault = self.fault.lock().unwrap();
        match fault.take() {
            Some((at, 0, error)) if at == path => return Err(error),
            Some((at, ahead, error)) if at == path => *fault = Some((at, ahead - 1, error)),
            other => *fault = other,
        }
        Ok(())
    }
}

impl Metadata for Failing {
    fn get(&self, path: &str) -> io::Result<String> {
        self.asked(path)?;
        self.inner.get(path)
    }

    fn cover(&self, _: Instant) -> io::Result<()> {
        self.asked(TOKEN)
    }
}

#[test]
fn one_failed_request_ahead_of_every_driver_write_leaves_the_earlier_record_and_the_command_then_binds()
 {
    for volume in [false, true] {
        for path in [LISTING, TOKEN] {
            let case = format!("{path}, volume: {volume}");
            let fixture = Fixture::new(4096);
            let binder = new_binder(&fixture);
            let stale = rebooted(&fixture, &binder, (volume, true));
            let writes = binder.kernel.writes.borrow().len();
            let metadata = Failing::new(path, 0, io::ErrorKind::TimedOut.into());
            let manifest = Fixture::manifest_of(&binder.host);
            let request = toward(volume, &PEERS, &metadata, &manifest);
            let refused = earlier(&binder, &request);
            assert!(
                matches!(refused, Err(BindError::Eni(EniError::Metadata(..)))),
                "{case}: {refused:?}"
            );
            assert_eq!(
                (
                    record(&binder),
                    binder.kernel.writes.borrow().len(),
                    drivers(&fixture)
                ),
                (Some(stale), writes, kernel_drivers()),
                "{case}: the record byte for byte, and no driver write"
            );
            let (cleared, _) = earlier(&binder, &request).expect(&case);
            assert_eq!(
                (cleared.as_str(), drivers(&fixture)),
                (BOOT, bound_drivers(volume)),
                "{case}: the same command, once the service answers"
            );
        }
    }
}

/// The earlier record's lines in the reverse of the writer's order. A reader takes them in any order, so a run that
/// encodes the record it read puts other bytes in its place.
fn reordered(binder: &Binder<FakeKernel>) -> Vec<u8> {
    let path = mappings_path(&binder.state_dir);
    let read = Mappings::read(&path).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    let lines: String = text.lines().rev().map(|line| format!("{line}\n")).collect();
    put_back(binder, lines.as_bytes());
    assert_eq!(Mappings::read(&path).ok(), Some(read), "premise");
    lines.into_bytes()
}

/// What a run meets: the steps at which the fixture changes, the outcomes of its record writes, its metadata
/// service, and a device's lock that another holder has.
struct Met {
    steps: VecDeque<Step>,
    writes: Vec<(RecordStep, Scripted)>,
    metadata: Failing,
    lock: Option<DeviceLock>,
}

impl Met {
    fn nothing() -> Self {
        Self {
            steps: VecDeque::new(),
            writes: Vec::new(),
            metadata: Failing {
                inner: FakeMetadata::new(),
                fault: Mutex::new(None),
            },
            lock: None,
        }
    }

    /// `act` on the fixture, ahead of the run or, for `second`, between the run's record and its second check.
    fn changed(fixture: &Rc<Fixture>, second: bool, act: fn(&Fixture)) -> Self {
        let mut met = Self::nothing();
        if second {
            let fixture = Rc::clone(fixture);
            let step: Step = ("secondCapture", Box::new(move || act(&fixture)));
            met.steps.push_back(step);
        } else {
            act(fixture);
        }
        met
    }

    fn listing(fixture: &Rc<Fixture>, second: bool, listing: Listing) -> Self {
        let mut met = Self::changed(fixture, second, |_| ());
        (met.steps).extend(listing_tries(fixture, listing, UNUSED_TRIES).0);
        met
    }
}

/// Every refusal of the binder behind which `kestrike-bind --earlier-boot` ends at status 75, where its unit makes
/// the same run again by itself.
#[test]
fn each_refusal_that_the_unit_runs_again_leaves_the_record_byte_for_byte_and_the_next_run_names_the_same_peer()
 {
    type Meets = Box<dyn Fn(&Rc<Fixture>) -> Met>;
    let mut rows: Vec<(String, bool, Meets)> = Vec::new();
    let answered = |status| io::Error::new(io::ErrorKind::InvalidData, Answered(status));
    for (path, volume) in [(LISTING, true), (TOKEN, true), (TOKEN, false)] {
        for fault in 0..4 {
            let error = move || match fault {
                0 => io::ErrorKind::TimedOut.into(),
                1 => io::Error::from_raw_os_error(libc::ECONNRESET),
                2 => answered(500),
                _ => answered(503),
            };
            let cause = [
                "NoAnswer(timed out)",
                "NoAnswer(Connection reset by peer (os error 104))",
                "Status(500)",
                "Status(503)",
            ][fault];
            let meets = move |_: &Rc<Fixture>| Met {
                metadata: Failing::new(path, 0, error()),
                ..Met::nothing()
            };
            let refusal = format!("Eni(Metadata(\"{path}\", {cause}))");
            rows.push((refusal, volume, Box::new(meets)));
        }
    }
    let hop = |fixture: &Rc<Fixture>| {
        stale_gateway(fixture);
        Met::nothing()
    };
    rows.push(("Eni(NextHop(10.0.1.1))".to_owned(), true, Box::new(hop)));
    let gone: fn(&Fixture) = |fixture| {
        fs::remove_dir_all(fixture.host.sys.join("class/nvme/nvme1")).unwrap();
    };
    let bare: fn(&Fixture) = |fixture| {
        fs::remove_dir_all(fixture.host.sys.join("class/nvme/nvme1/nvme1n1")).unwrap();
    };
    for second in [false, true] {
        for (code, act) in [("not-found", gone), ("namespaces count=0", bare)] {
            let meets = move |fixture: &Rc<Fixture>| Met::changed(fixture, second, act);
            rows.push((format!("identity: {code}"), true, Box::new(meets)));
        }
        for (cause, listing) in [("rings-listing", RINGS), ("processes-listing", WALK)] {
            let meets = move |fixture: &Rc<Fixture>| Met::listing(fixture, second, listing);
            let refusal = format!("identity: unverifiable what={cause}");
            rows.push((refusal, true, Box::new(meets)));
        }
    }
    for errno in [libc::ENOSPC, libc::EDQUOT, libc::EROFS] {
        let cause = io::Error::from_raw_os_error(errno);
        let again = "in the write of the earlier boot's record behind";
        let one = format!("mappings failed: {cause}; ");
        let two = format!("mappings failed: {cause}, {again}: {cause}; ");
        let both = vec![(RecordStep::Create, Scripted::Errno(errno)); 2];
        let first = WRITE.map(|step| (one.clone(), nth(step, 1, errno)));
        for (refusal, writes) in first.into_iter().chain([(two, both)]) {
            let meets = move |_: &Rc<Fixture>| Met {
                writes: writes.clone(),
                ..Met::nothing()
            };
            rows.push((refusal, true, Box::new(meets)));
        }
    }
    let held = |fixture: &Rc<Fixture>| Met {
        lock: Some(DeviceLock::acquire(&fixture.device_locks(), BDF).unwrap()),
        ..Met::nothing()
    };
    rows.push(("Lock(Kind(WouldBlock))".to_owned(), true, Box::new(held)));

    let mut wrong = Vec::new();
    for (row, (refusal, volume, meets)) in rows.into_iter().enumerate() {
        let fixture = Rc::new(Fixture::new(4096));
        let binder = new_binder(&fixture);
        rebooted(&fixture, &binder, (volume, true));
        let stale = reordered(&binder);
        let met = meets(&fixture);
        let manifest = Fixture::manifest_of(&binder.host);
        let request = toward(volume, &PEERS[1..], &met.metadata, &manifest);
        let writes = binder.kernel.writes.borrow().len();
        let run = || telling(&binder, &request);
        let ((answer, first), _) = scripted_run(&met.writes, |_| {}, || under(met.steps, run));
        drop(met.lock);
        let left = record(&binder);
        let untouched = binder.kernel.writes.borrow().len() == writes;
        let (_, second) = run();
        let as_refused = matches!(&answer, Err(line) if line.starts_with(&refusal));
        let seen = (as_refused, untouched, left == Some(stale), first, second);
        if seen != (true, true, true, left_out("10.0.1.9"), left_out("10.0.1.9")) {
            wrong.push(format!(
                "{row} {refusal}, volume: {volume}: {answer:?}: {seen:?}"
            ));
        }
    }
    assert!(
        wrong.is_empty(),
        "(the refusal, no driver write, the record byte for byte, the peers that the run names, those that the \
         next run names): {wrong:#?}"
    );
}

#[test]
fn a_failed_request_of_the_interface_s_second_check_has_a_name_of_its_own() {
    for volume in [false, true] {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        rebooted(&fixture, &binder, (volume, true));
        let writes = binder.kernel.writes.borrow().len();
        let metadata = Failing::new(LISTING, 1, io::ErrorKind::TimedOut.into());
        let manifest = Fixture::manifest_of(&binder.host);
        let refused = earlier(&binder, &toward(volume, &PEERS, &metadata, &manifest));
        assert_eq!(
            refused.map_err(|refusal| refusal.to_string()).err(),
            Some(format!(
                "Eni(MetadataRecheck(\"{LISTING}\", NoAnswer(timed out)))"
            )),
            "volume: {volume}"
        );
        assert_eq!(
            (
                binder.kernel.writes.borrow().len() > writes,
                drivers(&fixture),
                recorded_boot(&binder).as_deref()
            ),
            (volume, kernel_drivers(), Some(BOOT)),
            "volume: {volume}: (a driver was written, the drivers behind the run, the record's boot)"
        );
    }
}

#[test]
fn one_silent_next_hop_leaves_the_earlier_record_and_the_command_then_binds() {
    let gateway = Ipv4Addr::new(10, 0, 1, 1);
    for volume in [false, true] {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        let stale = rebooted(&fixture, &binder, (volume, true));
        stale_gateway(&fixture);
        let writes = binder.kernel.writes.borrow().len();
        let (metadata, manifest) = (FakeMetadata::new(), Fixture::manifest_of(&binder.host));
        let request = toward(volume, &PEERS, &metadata, &manifest);
        let refused = earlier(&binder, &request);
        assert!(
            matches!(refused, Err(BindError::Eni(EniError::NextHop(hop))) if hop == gateway),
            "volume: {volume}: {refused:?}"
        );
        assert_eq!(
            (
                record(&binder),
                binder.kernel.writes.borrow().len(),
                drivers(&fixture)
            ),
            (Some(stale), writes, kernel_drivers()),
            "volume: {volume}: the record byte for byte, and no driver write"
        );
        let mut answers = binder.kernel.answers.borrow_mut();
        answers.insert(gateway, "0a:00:00:00:01:01");
        drop(answers);
        let (cleared, _) = earlier(&binder, &request).expect("the hop answers");
        assert_eq!(
            (cleared.as_str(), drivers(&fixture)),
            (BOOT, bound_drivers(volume)),
            "volume: {volume}"
        );
    }
}
