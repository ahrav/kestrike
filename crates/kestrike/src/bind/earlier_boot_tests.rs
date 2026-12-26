use std::fs;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

use super::binder::{
    BindError, BindRequest, Binder, EarlierRecord, EniRequest, VFIO, mappings_path,
};
use super::binder_tests::{
    ALLOWLISTED, LATER_BOOT, PEERS, kernel_logs, new_binder, observed, rebooted, request, untouched,
};
use super::fixture::{BDF, BOOT, ENI_BDF, FakeKernel, FakeMetadata, Fixture, VOLUME};
use super::identity::IdentityError;
use super::kind::{DeviceKind, DeviceRequest};
use super::kind_tests::admitted;
use super::mappings::{Mappings, MappingsError};
use super::replay_control;
use super::unused_again_tests::{second_readings, under};
use super::wc::WcManifest;

const THIRD_BOOT: &str = "6f2a9a1c-0000-4000-8000-000000000003";
const OTHER_VOLUME: &str = "vol-0fedcba9876543210";
const OTHER_ENI: &str = "eni-0fedcba9876543210";
const OTHER_SERIAL: &str = "AWS1F2E3D4C5B6A7980";
const UNBIND: &str = "nvme/unbind=0000:00:1f.0";
const EMPTY_BDF: &str = "0000:00:1d.0";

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
    let read = Mappings::read(&mappings_path(&binder.state_dir));
    read.ok().map(|mappings| mappings.boot)
}

fn earlier(
    binder: &Binder<FakeKernel>,
    request: &BindRequest<'_>,
) -> Result<(String, Mappings), BindError> {
    binder.bind_earlier(request).0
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
    let ahead = replay_control::ahead_of(phase, move || panic!("the run ends ahead of {phase}"));
    let ended = catch_unwind(AssertUnwindSafe(|| earlier(binder, request)));
    drop(ahead);
    assert!(ended.is_err(), "premise: the run reached {phase}");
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
        fs::write(mappings_path(&binder.state_dir), &stale).unwrap();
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
    let cases: [(&str, (bool, bool), Devices<'_>); 7] = [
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
    let (metadata, manifest) = (FakeMetadata::new(), Fixture::manifest_of(&binder.host));
    binder.kernel.fail.replace(Some("ena/unbind=0000:00:06.0"));
    binder.kernel.ignore.replace(Some("nvme/bind"));
    let refused = earlier(&binder, &request(true, true, &metadata, &manifest, &[]));
    assert!(
        matches!(refused, Err(BindError::Unrestored(_))),
        "{refused:?}"
    );
    assert_eq!(recorded_boot(&binder).as_deref(), Some(LATER_BOOT));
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
fn a_run_cut_between_a_refused_bind_s_removal_and_the_earlier_record_s_write_leaves_none() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    rebooted(&fixture, &binder, (true, false));
    let manifest = Fixture::manifest_of(&binder.host);
    let request = volume(DeviceRequest::ebs(VOLUME), &manifest);
    binder.kernel.fail.replace(Some(UNBIND));
    cut("republish", &binder, &request);
    assert_eq!(
        (record(&binder), drivers(&fixture)),
        (None, kernel_drivers())
    );
    let logs = kernel_logs(&binder);
    let refused = earlier(&binder, &request);
    assert!(
        matches!(&refused, Err(BindError::Mappings(MappingsError::Io(error)))
            if error.kind() == io::ErrorKind::NotFound),
        "{refused:?}"
    );
    assert_eq!(
        (kernel_logs(&binder), drivers(&fixture)),
        (logs, kernel_drivers())
    );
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
    let path = mappings_path(&binder.state_dir);
    let mut moved = Mappings::read(&path).expect("premise: the record of the earlier boot reads");
    let recorded = moved
        .nvme
        .as_mut()
        .expect("premise: the record names the volume");
    recorded.bdf = EMPTY_BDF.to_owned();
    fs::remove_file(&path).unwrap();
    moved.write(&path).unwrap();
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
}
