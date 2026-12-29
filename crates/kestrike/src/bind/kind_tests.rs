use std::fs;
use std::path::{Path, PathBuf};

use super::binder::{BindError, BindRequest, Binder, mappings_path};
use super::binder_tests::{ALLOWLISTED, GUEST, guest_fixture, new_binder, observed, untouched};
use super::fixture::{BDF, FakeKernel, Fixture, VOLUME};
use super::identity::{IDENTITIES, IdentityError, SerialRule, format_pci};
use super::kind::{DeviceKind, DeviceRequest, is_serial};
use super::mappings::{Mappings, MappingsError};
use super::mappings_tests::sample;
use super::record_step::{SCRIPT, Script};

const EBS_MODEL: &str = "Amazon Elastic Block Store";
const INSTANCE_MODEL: &str = "Amazon EC2 NVMe Instance Storage";
const VOLUME_SERIAL: &str = "vol0123456789abcdef0";
const STATED: &str = "AWS1F2E3D4C5B6A7980";

fn retyped(model: &str, device: u16, serial: &str) -> Fixture {
    let fixture = Fixture::new(4096);
    fixture.file("sys/class/nvme/nvme1/model", &format!("{model:<40}\n"));
    fixture.file(
        &format!("sys/bus/pci/devices/{BDF}/device"),
        &format!("0x{device:04x}\n"),
    );
    fixture.file("sys/class/nvme/nvme1/serial", &format!("{serial:<20}\n"));
    fixture
}

fn request(kind: DeviceKind, serial: Option<&str>) -> DeviceRequest<'_> {
    DeviceRequest {
        kind,
        volume: VOLUME,
        serial,
    }
}

fn bind(binder: &Binder<FakeKernel>, device: DeviceRequest<'_>) -> Result<Mappings, BindError> {
    let manifest = Fixture::manifest_of(&binder.host);
    binder.bind(&BindRequest {
        device: Some(device),
        eni: None,
        posture: ALLOWLISTED,
        wc: &manifest,
        others: &[],
    })
}

pub(super) fn admitted() -> [(
    &'static str,
    Fixture,
    DeviceRequest<'static>,
    DeviceKind,
    &'static str,
); 5] {
    [
        (
            "ebs with no --kind on 8061",
            retyped(EBS_MODEL, 0x8061, VOLUME_SERIAL),
            DeviceRequest::stated(None, VOLUME, None),
            DeviceKind::Ebs,
            VOLUME_SERIAL,
        ),
        (
            "ebs on 8061",
            retyped(EBS_MODEL, 0x8061, VOLUME_SERIAL),
            DeviceRequest::stated(Some(DeviceKind::Ebs), VOLUME, None),
            DeviceKind::Ebs,
            VOLUME_SERIAL,
        ),
        (
            "hdd on 8061",
            retyped(EBS_MODEL, 0x8061, VOLUME_SERIAL),
            request(DeviceKind::Hdd, None),
            DeviceKind::Hdd,
            VOLUME_SERIAL,
        ),
        (
            "nvme on cd01",
            retyped(INSTANCE_MODEL, 0xcd01, STATED),
            request(DeviceKind::Nvme, Some(STATED)),
            DeviceKind::Nvme,
            STATED,
        ),
        (
            "hdd on cd02",
            retyped(INSTANCE_MODEL, 0xcd02, STATED),
            request(DeviceKind::Hdd, Some(STATED)),
            DeviceKind::Hdd,
            STATED,
        ),
    ]
}

#[test]
fn each_kind_binds_each_controller_its_rows_admit_and_records_kind_serial_and_pair() {
    let mut wrong = Vec::new();
    for (case, fixture, device, kind, serial) in admitted() {
        let binder = new_binder(&fixture);
        let pci = fixture.host.pci_id(BDF);
        let bound = bind(&binder, device).map(|mappings| mappings.nvme);
        let path = mappings_path(&fixture.state_dir());
        let text = fs::read_to_string(&path).unwrap_or_default();
        let read = Mappings::read(&path)
            .ok()
            .and_then(|mappings| mappings.nvme);
        let driver = observed(&fixture, BDF).0;
        drop(fixture);
        let Ok(Some(nvme)) = bound else {
            wrong.push(format!("{case}: {bound:?}"));
            continue;
        };
        let lines = [
            format!("nvme.volume={VOLUME}\n"),
            format!("nvme.kind={kind}\n"),
            format!("nvme.serial={serial}\n"),
            format!("nvme.pci=1d0f:{:04x}\n", pci.map_or(0, |pci| pci.1)),
        ];
        if (nvme.kind, nvme.serial.as_str(), Some(nvme.pci)) != (kind, serial, pci)
            || nvme.volume != VOLUME
            || !format!("{nvme:?}").contains(&format!("kind: {}, ", kind.name()))
            || !lines.iter().all(|line| text.contains(line.as_str()))
            || read.as_ref() != Some(&nvme)
            || driver.as_deref() != Some("vfio-pci")
        {
            wrong.push(format!("{case}: {nvme:?} {text:?} {driver:?}"));
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
}

fn release_after(
    fixture: &Fixture,
    device: DeviceRequest<'_>,
    change: impl Fn(&Fixture, &str),
) -> (String, bool, Option<String>, bool) {
    bind(&new_binder(fixture), device).expect("premise: the controller binds");
    let path = mappings_path(&fixture.state_dir());
    change(fixture, &fs::read_to_string(&path).unwrap());
    let before = fs::read(&path).unwrap();
    let binder = new_binder(fixture);
    let answer = match binder.release(&[]) {
        Err(BindError::NotRecorded(_)) => "NotRecorded".to_owned(),
        other => format!("{other:?}"),
    };
    let kept = fs::read(&path).ok() == Some(before);
    (answer, untouched(&binder), observed(fixture, BDF).0, kept)
}

fn edit_record(fixture: &Fixture, text: &str, from: &str, to: &str) {
    assert!(text.contains(from), "premise: the record holds {from:?}");
    let path = mappings_path(&fixture.state_dir());
    fs::write(&path, text.replacen(from, to, 1)).unwrap();
}

#[test]
fn a_test_host_s_identity_stands_in_each_row_that_names_the_ebs_identity() {
    let guest = guest_fixture();
    let ebs = Fixture::new(4096);
    let host = |fixture: &Fixture| fixture.host.clone().expecting(GUEST);
    let mut wrong = Vec::new();
    for kind in [DeviceKind::Ebs, DeviceKind::Hdd] {
        let device = request(kind, None);
        let admitted = host(&guest)
            .resolve(&device)
            .map(|found| (found.kind, found.pci));
        let refused = host(&ebs).resolve(&device);
        let model = IdentityError::KindModel {
            kind,
            read: Some(EBS_MODEL.to_owned()),
        };
        if admitted != Ok((kind, GUEST.pci)) || refused != Err(model) {
            wrong.push(format!("{kind}: {admitted:?} {refused:?}"));
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
}

#[test]
fn release_restores_a_record_of_each_kind_whose_live_pair_the_table_admits() {
    let mut wrong = Vec::new();
    for (case, fixture, device, _, _) in admitted() {
        let outcome = release_after(&fixture, device, |_, _| {});
        let gone = !mappings_path(&fixture.state_dir()).exists();
        if (outcome.0.as_str(), outcome.2.as_deref(), gone) != ("Ok(())", Some("nvme"), true) {
            wrong.push(format!("{case}: {outcome:?} {gone}"));
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
}

#[test]
fn release_answers_not_recorded_unless_the_live_pair_is_the_recorded_pair_the_table_admits() {
    type Change = fn(&Fixture, &str);
    let cases: [(&str, Fixture, DeviceRequest<'static>, Change); 6] = [
        (
            "nvme whose live pair changed to cd02",
            retyped(INSTANCE_MODEL, 0xcd01, STATED),
            request(DeviceKind::Nvme, Some(STATED)),
            |fixture, _| {
                fixture.file(&format!("sys/bus/pci/devices/{BDF}/device"), "0xcd02\n");
            },
        ),
        (
            "hdd on cd02 recorded as 8061",
            retyped(INSTANCE_MODEL, 0xcd02, STATED),
            request(DeviceKind::Hdd, Some(STATED)),
            |fixture, text| edit_record(fixture, text, "nvme.pci=1d0f:cd02", "nvme.pci=1d0f:8061"),
        ),
        (
            "hdd on 8061 recorded as nvme",
            retyped(EBS_MODEL, 0x8061, VOLUME_SERIAL),
            request(DeviceKind::Hdd, None),
            |fixture, text| edit_record(fixture, text, "nvme.kind=hdd", "nvme.kind=nvme"),
        ),
        (
            "nvme on cd01 recorded as ebs",
            retyped(INSTANCE_MODEL, 0xcd01, STATED),
            request(DeviceKind::Nvme, Some(STATED)),
            |fixture, text| edit_record(fixture, text, "nvme.kind=nvme", "nvme.kind=ebs"),
        ),
        (
            "nvme whose live vendor changed",
            retyped(INSTANCE_MODEL, 0xcd01, STATED),
            request(DeviceKind::Nvme, Some(STATED)),
            |fixture, _| {
                fixture.file(&format!("sys/bus/pci/devices/{BDF}/vendor"), "0x1d0e\n");
            },
        ),
        (
            "nvme whose live and recorded vendor match no row",
            retyped(INSTANCE_MODEL, 0xcd01, STATED),
            request(DeviceKind::Nvme, Some(STATED)),
            |fixture, text| {
                edit_record(fixture, text, "nvme.pci=1d0f:cd01", "nvme.pci=1d0e:cd01");
                fixture.file(&format!("sys/bus/pci/devices/{BDF}/vendor"), "0x1d0e\n");
            },
        ),
    ];
    let mut wrong = Vec::new();
    for (case, fixture, device, change) in cases {
        let outcome = release_after(&fixture, device, change);
        let expected = (
            "NotRecorded".to_owned(),
            true,
            Some("vfio-pci".to_owned()),
            true,
        );
        if outcome != expected {
            wrong.push(format!("{case}: {outcome:?}"));
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
}

#[test]
fn release_of_a_format_3_record_names_both_formats_and_moves_nothing() {
    let fixture = retyped(EBS_MODEL, 0x8061, VOLUME_SERIAL);
    let outcome = release_after(&fixture, DeviceRequest::ebs(VOLUME), |fixture, text| {
        let older: String = (text.lines())
            .filter(|line| {
                !["nvme.kind=", "nvme.serial=", "nvme.pci=", "nvme.mark="]
                    .iter()
                    .any(|key| line.starts_with(key))
            })
            .map(|line| format!("{line}\n"))
            .collect();
        edit_record(fixture, &older, "format=5", "format=3");
    });
    let build = super::MAPPINGS_VERSION;
    let expected = (
        format!("Err(Mappings(OtherVersion {{ record: 3, build: {build} }}))"),
        true,
        Some("vfio-pci".to_owned()),
        true,
    );
    assert_eq!(outcome, expected);
}

fn refused(fixture: &Fixture, device: DeviceRequest<'_>) -> (Result<(), IdentityError>, bool) {
    let binder = new_binder(fixture);
    SCRIPT.set(Some(Script {
        outcomes: vec![],
        reached: vec![],
        observe: Box::new(|_| {}),
    }));
    let bound = bind(&binder, device);
    let reached = SCRIPT.take().map(|script| script.reached.len());
    let answer = match bound {
        Ok(_) => Ok(()),
        Err(BindError::Identity(error)) => Err(error),
        Err(other) => panic!("a refusal outside identity: {other:?}"),
    };
    let still = untouched(&binder)
        && reached == Some(0)
        && !mappings_path(&fixture.state_dir()).exists()
        && observed(fixture, BDF).0.as_deref() == Some("nvme");
    (answer, still)
}

fn refusals(cases: Vec<(Fixture, DeviceRequest<'_>, IdentityError)>) -> Vec<String> {
    cases
        .into_iter()
        .filter_map(|(fixture, device, expected)| {
            let (answer, still) = refused(&fixture, device);
            (answer != Err(expected.clone()) || !still)
                .then(|| format!("{device:?}: {answer:?}, untouched {still}, wanted {expected:?}"))
        })
        .collect()
}

#[test]
fn a_stated_serial_is_the_only_lookup_key() {
    let unnamed = retyped(INSTANCE_MODEL, 0xcd01, VOLUME_SERIAL);
    let twice = retyped(INSTANCE_MODEL, 0xcd01, STATED);
    twice.controller("nvme2", "0000:00:1e.0", STATED, 4096);
    let device = request(DeviceKind::Nvme, Some(STATED));
    assert_eq!(
        [refused(&unnamed, device), refused(&twice, device)],
        [
            (Err(IdentityError::NotFound), true),
            (Err(IdentityError::Duplicate), true)
        ]
    );
}

#[test]
fn a_stated_serial_finds_only_the_controller_whose_serial_equals_it_byte_for_byte() {
    let lowered = STATED.to_ascii_lowercase();
    let longer = format!("{STATED}0");
    let last = format!("{}1", &STATED[..STATED.len() - 1]);
    assert_eq!(last.len(), STATED.len());
    let mut wrong = Vec::new();
    for stated in [
        lowered.as_str(),
        &STATED[..STATED.len() - 1],
        longer.as_str(),
        last.as_str(),
    ] {
        let fixture = retyped(INSTANCE_MODEL, 0xcd01, STATED);
        let outcome = refused(&fixture, request(DeviceKind::Nvme, Some(stated)));
        if outcome != (Err(IdentityError::NotFound), true) || !is_serial(stated) {
            wrong.push(format!("{stated:?}: {outcome:?}"));
        }
    }
    let spaced = retyped(INSTANCE_MODEL, 0xcd01, &format!(" {STATED}"));
    let outcome = refused(&spaced, request(DeviceKind::Nvme, Some(STATED)));
    if outcome != (Err(IdentityError::NotFound), true) {
        wrong.push(format!("a live serial behind one space: {outcome:?}"));
    }
    assert_eq!(wrong, Vec::<String>::new());
}

#[test]
fn resolution_answers_the_earlier_refusal_of_two() {
    let ebs_on_cd00 = retyped(EBS_MODEL, 0xcd00, STATED);
    let instance_on_cd00 = retyped(INSTANCE_MODEL, 0xcd00, VOLUME_SERIAL);
    let unlinked = retyped(INSTANCE_MODEL, 0xcd01, VOLUME_SERIAL);
    fs::remove_file(unlinked.host.sys.join("class/nvme/nvme1/device")).unwrap();
    let bad_size = retyped(EBS_MODEL, 0x8061, STATED);
    bad_size.file("sys/class/nvme/nvme1/nvme1n1/size", "x\n");
    let two_namespaces = retyped(EBS_MODEL, 0x8061, STATED);
    fs::create_dir_all(two_namespaces.host.sys.join("class/nvme/nvme1/nvme1n2")).unwrap();
    let no_namespace = retyped(INSTANCE_MODEL, 0xcd01, VOLUME_SERIAL);
    fs::remove_dir_all(no_namespace.host.sys.join("class/nvme/nvme1/nvme1n1")).unwrap();
    let no_mounts = retyped(INSTANCE_MODEL, 0xcd01, STATED);
    fs::remove_file(no_mounts.host.proc.join("thread-self/mountinfo")).unwrap();
    let without_mounts = [STATED, "AWS 1"].map(|serial| {
        let device = request(DeviceKind::Nvme, Some(serial));
        no_mounts.host.resolve(&device).map(|found| found.bdf)
    });
    let wrong = refusals(vec![
        (
            ebs_on_cd00,
            request(DeviceKind::Ebs, Some(STATED)),
            IdentityError::KindPci {
                kind: DeviceKind::Ebs,
                read: Some((0x1d0f, 0xcd00)),
            },
        ),
        (
            instance_on_cd00,
            request(DeviceKind::Nvme, None),
            IdentityError::KindPci {
                kind: DeviceKind::Nvme,
                read: Some((0x1d0f, 0xcd00)),
            },
        ),
        (
            unlinked,
            request(DeviceKind::Ebs, None),
            IdentityError::Attribute("device"),
        ),
        (
            bad_size,
            request(DeviceKind::Ebs, Some(STATED)),
            IdentityError::SerialStated {
                kind: DeviceKind::Ebs,
            },
        ),
        (
            two_namespaces,
            request(DeviceKind::Ebs, Some(STATED)),
            IdentityError::SerialStated {
                kind: DeviceKind::Ebs,
            },
        ),
        (
            no_namespace,
            request(DeviceKind::Nvme, None),
            IdentityError::SerialMissing {
                kind: DeviceKind::Nvme,
            },
        ),
    ]);
    assert_eq!(
        without_mounts,
        [
            Err(IdentityError::Unverifiable("mounts")),
            Err(IdentityError::SerialGrammar)
        ]
    );
    assert_eq!(wrong, Vec::<String>::new());
}

#[test]
fn kind_model_refuses_a_kind_the_controller_model_contradicts() {
    let wrong = refusals(vec![
        (
            retyped(INSTANCE_MODEL, 0xcd01, VOLUME_SERIAL),
            request(DeviceKind::Ebs, None),
            IdentityError::KindModel {
                kind: DeviceKind::Ebs,
                read: Some(INSTANCE_MODEL.to_owned()),
            },
        ),
        (
            retyped(EBS_MODEL, 0x8061, STATED),
            request(DeviceKind::Nvme, Some(STATED)),
            IdentityError::KindModel {
                kind: DeviceKind::Nvme,
                read: Some(EBS_MODEL.to_owned()),
            },
        ),
    ]);
    assert_eq!(wrong, Vec::<String>::new());
}

#[test]
fn kind_model_reads_none_for_an_unreadable_model() {
    let fixture = retyped(EBS_MODEL, 0x8061, VOLUME_SERIAL);
    let model = fixture.host.sys.join("class/nvme/nvme1/model");
    fs::remove_file(&model).unwrap();
    fs::create_dir(&model).unwrap();
    let (answer, still) = refused(&fixture, DeviceRequest::ebs(VOLUME));
    let expected = IdentityError::KindModel {
        kind: DeviceKind::Ebs,
        read: None,
    };
    assert_eq!((answer, still), (Err(expected), true));
}

#[test]
fn kind_pci_refuses_a_kind_the_controller_pci_pair_contradicts() {
    let pci = |kind, device| IdentityError::KindPci {
        kind,
        read: Some((0x1d0f, device)),
    };
    let wrong = refusals(vec![
        (
            retyped(EBS_MODEL, 0xcd00, VOLUME_SERIAL),
            request(DeviceKind::Ebs, None),
            pci(DeviceKind::Ebs, 0xcd00),
        ),
        (
            retyped(EBS_MODEL, 0xcd00, VOLUME_SERIAL),
            request(DeviceKind::Hdd, None),
            pci(DeviceKind::Hdd, 0xcd00),
        ),
        (
            retyped(INSTANCE_MODEL, 0xcd02, STATED),
            request(DeviceKind::Nvme, Some(STATED)),
            pci(DeviceKind::Nvme, 0xcd02),
        ),
        (
            retyped(INSTANCE_MODEL, 0xcd01, STATED),
            request(DeviceKind::Hdd, Some(STATED)),
            pci(DeviceKind::Hdd, 0xcd01),
        ),
        (
            retyped(EBS_MODEL, 0xcd02, VOLUME_SERIAL),
            request(DeviceKind::Hdd, None),
            pci(DeviceKind::Hdd, 0xcd02),
        ),
        (
            retyped(INSTANCE_MODEL, 0x8061, STATED),
            request(DeviceKind::Hdd, Some(STATED)),
            pci(DeviceKind::Hdd, 0x8061),
        ),
        (
            retyped(INSTANCE_MODEL, 0xcd00, STATED),
            request(DeviceKind::Nvme, Some(STATED)),
            pci(DeviceKind::Nvme, 0xcd00),
        ),
    ]);
    assert_eq!(wrong, Vec::<String>::new());
}

#[test]
fn kind_pci_reads_none_for_an_unreadable_pair() {
    let fixture = retyped(INSTANCE_MODEL, 0xcd01, STATED);
    fs::remove_file(fixture.host.pci(BDF).join("device")).unwrap();
    let (answer, still) = refused(&fixture, request(DeviceKind::Nvme, Some(STATED)));
    let expected = IdentityError::KindPci {
        kind: DeviceKind::Nvme,
        read: None,
    };
    assert_eq!((answer, still), (Err(expected), true));
}

#[test]
fn serial_stated_refuses_a_serial_stated_for_a_volume_id_row() {
    let wrong = refusals(
        [DeviceKind::Ebs, DeviceKind::Hdd]
            .into_iter()
            .map(|kind| {
                (
                    retyped(EBS_MODEL, 0x8061, STATED),
                    request(kind, Some(STATED)),
                    IdentityError::SerialStated { kind },
                )
            })
            .collect(),
    );
    assert_eq!(wrong, Vec::<String>::new());
}

#[test]
fn serial_missing_refuses_a_stated_serial_row_found_by_the_volume_id() {
    let wrong = refusals(vec![
        (
            retyped(INSTANCE_MODEL, 0xcd01, VOLUME_SERIAL),
            request(DeviceKind::Nvme, None),
            IdentityError::SerialMissing {
                kind: DeviceKind::Nvme,
            },
        ),
        (
            retyped(INSTANCE_MODEL, 0xcd02, VOLUME_SERIAL),
            request(DeviceKind::Hdd, None),
            IdentityError::SerialMissing {
                kind: DeviceKind::Hdd,
            },
        ),
    ]);
    assert_eq!(wrong, Vec::<String>::new());
}

#[test]
fn serial_grammar_refuses_a_stated_serial_outside_its_grammar_after_the_volume_id() {
    let long = "A".repeat(21);
    let mut wrong = Vec::new();
    for serial in [
        "",
        long.as_str(),
        "AWS 1",
        "AWS=1",
        "AWS\t1",
        "AWS\u{e9}1",
        "AWS\u{7f}",
    ] {
        let fixture = retyped(INSTANCE_MODEL, 0xcd01, STATED);
        let (answer, still) = refused(&fixture, request(DeviceKind::Nvme, Some(serial)));
        if (answer.clone(), still) != (Err(IdentityError::SerialGrammar), true) || is_serial(serial)
        {
            wrong.push(format!("{serial:?}: {answer:?} {still}"));
        }
    }
    let fixture = Fixture::new(4096);
    let malformed = DeviceRequest {
        kind: DeviceKind::Nvme,
        volume: "vol-xyz",
        serial: Some(""),
    };
    assert_eq!(
        refused(&fixture, malformed),
        (Err(IdentityError::VolumeId), true)
    );
    assert!(
        is_serial(&"!~".repeat(10)) && is_serial("!"),
        "premise: the grammar's bounds admit"
    );
    assert_eq!(wrong, Vec::<String>::new());
}

#[test]
fn a_stated_serial_needs_a_volume_id_the_cache_accepts() {
    let mut wrong = Vec::new();
    for volume in ["vol-0123456789ABCDEF0", "vol-0123456789abcdef01", "VOL0123"] {
        for serial in [STATED, "", "AWS9"] {
            let fixture = retyped(INSTANCE_MODEL, 0xcd01, STATED);
            let device = DeviceRequest {
                kind: DeviceKind::Nvme,
                volume,
                serial: Some(serial),
            };
            let outcome = refused(&fixture, device);
            if outcome != (Err(IdentityError::VolumeId), true) {
                wrong.push(format!("{volume} {serial:?}: {outcome:?}"));
            }
        }
    }
    let fixture = retyped(INSTANCE_MODEL, 0xcd02, STATED);
    let device = DeviceRequest {
        kind: DeviceKind::Hdd,
        volume: "vol-0123456789abcdef01",
        serial: Some(STATED),
    };
    let outcome = refused(&fixture, device);
    if outcome != (Err(IdentityError::VolumeId), true) {
        wrong.push(format!("hdd on cd02 under an 18-digit name: {outcome:?}"));
    }
    for (volume, recorded) in [
        ("vol-0", "vol-0"),
        ("vol0123456789abcdef0", "vol-0123456789abcdef0"),
    ] {
        for (kind, device) in [(DeviceKind::Nvme, 0xcd01), (DeviceKind::Hdd, 0xcd02)] {
            let fixture = retyped(INSTANCE_MODEL, device, STATED);
            let request = DeviceRequest {
                kind,
                volume,
                serial: Some(STATED),
            };
            let bound = bind(&new_binder(&fixture), request).map(|mappings| mappings.nvme);
            let text = fs::read_to_string(mappings_path(&fixture.state_dir())).unwrap_or_default();
            let line = format!("\nnvme.volume={recorded}\n");
            match bound {
                Ok(Some(nvme)) if nvme.volume == recorded && text.contains(&line) => {}
                other => wrong.push(format!("{volume} {kind}: {other:?} {text:?}")),
            }
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
}

#[test]
fn an_identity_refusal_prints_its_code_and_each_value_it_read() {
    let cases = [
        (
            IdentityError::KindPci {
                kind: DeviceKind::Nvme,
                read: Some((0x1d0f, 0xcd02)),
            },
            "identity: kind-pci kind=nvme pci=1d0f:cd02",
        ),
        (
            IdentityError::KindPci {
                kind: DeviceKind::Hdd,
                read: None,
            },
            "identity: kind-pci kind=hdd pci=unreadable",
        ),
        (
            IdentityError::KindModel {
                kind: DeviceKind::Ebs,
                read: Some(INSTANCE_MODEL.to_owned()),
            },
            "identity: kind-model kind=ebs model=\"Amazon EC2 NVMe Instance Storage\"",
        ),
        (
            IdentityError::KindModel {
                kind: DeviceKind::Ebs,
                read: None,
            },
            "identity: kind-model kind=ebs model=unreadable",
        ),
        (
            IdentityError::SerialStated {
                kind: DeviceKind::Hdd,
            },
            "identity: serial-stated kind=hdd",
        ),
        (
            IdentityError::SerialMissing {
                kind: DeviceKind::Nvme,
            },
            "identity: serial-missing kind=nvme",
        ),
        (IdentityError::SerialGrammar, "identity: serial-grammar"),
        (IdentityError::VolumeId, "identity: volume-id"),
        (IdentityError::Namespaces(2), "identity: namespaces count=2"),
        (
            IdentityError::Attribute("device"),
            "identity: attribute name=device",
        ),
        (
            IdentityError::InUse("nvme1n1".to_owned()),
            "identity: in-use device=nvme1n1",
        ),
        (IdentityError::NotFound, "identity: not-found"),
        (IdentityError::Duplicate, "identity: duplicate"),
        (
            IdentityError::Unverifiable("mounts"),
            "identity: unverifiable what=mounts",
        ),
        (
            IdentityError::Unverifiable("controllers"),
            "identity: unverifiable what=controllers",
        ),
        (
            IdentityError::Substituted("nvme1n1".to_owned()),
            "identity: substituted namespace=nvme1n1",
        ),
    ];
    let printed: Vec<(String, &str)> = cases
        .into_iter()
        .map(|(error, text)| (BindError::Identity(error).to_string(), text))
        .filter(|(printed, text)| printed != text)
        .collect();
    assert_eq!(printed, Vec::<(String, &str)>::new());
}

fn records() -> Vec<Mappings> {
    [
        (DeviceKind::Ebs, VOLUME_SERIAL, 0x8061),
        (DeviceKind::Nvme, STATED, 0xcd01),
        (DeviceKind::Hdd, STATED, 0xcd02),
        (DeviceKind::Hdd, VOLUME_SERIAL, 0x8061),
    ]
    .into_iter()
    .map(|(kind, serial, device)| {
        let mut record = sample(None);
        let nvme = record.nvme.as_mut().unwrap();
        (nvme.kind, nvme.serial, nvme.pci) = (kind, serial.to_owned(), (0x1d0f, device));
        record
    })
    .collect()
}

fn both_readers(path: &Path) -> [Result<Mappings, String>; 2] {
    let plain = |result: Result<Mappings, MappingsError>| result.map_err(|e| format!("{e:?}"));
    [
        plain(Mappings::read(path)),
        plain(Mappings::read_regular(path)),
    ]
}

fn scratch(name: &str) -> PathBuf {
    crate::scratch::own_dir(&super::fixture::temp_base(), &format!("kind-{name}"), 0o700)
}

#[test]
fn a_format_4_record_of_each_kind_reads_back_equal_from_both_readers() {
    let dir = scratch("round-trip");
    let path = dir.join("mappings");
    let mut wrong = Vec::new();
    for record in records() {
        record.write(&path).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        let read = both_readers(&path);
        if !text.starts_with("format=4\n") || read != [Ok(record.clone()), Ok(record.clone())] {
            wrong.push(format!("{text:?}: {read:?}"));
        }
    }
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(wrong, Vec::<String>::new());
}

#[test]
fn each_new_key_missing_or_malformed_answers_format_naming_it() {
    let dir = scratch("new-keys");
    let path = dir.join("mappings");
    let record = records().remove(1);
    record.write(&path).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    let malformed: [(&str, &[&str]); 3] = [
        ("nvme.kind", &["", "EBS", "ssd", "nvme "]),
        (
            "nvme.serial",
            &["", "AWS 1", "AWS=1", &"A".repeat(21), "AWS\u{e9}"],
        ),
        (
            "nvme.pci",
            &[
                "",
                "1D0F:CD01",
                "1d0fcd01",
                "1d0f:cd0",
                "0x1d0f:cd01",
                "1d0f:cd01:0",
            ],
        ),
    ];
    let mut wrong = Vec::new();
    for (key, values) in malformed {
        let line = text
            .lines()
            .find(|line| line.starts_with(&format!("{key}=")))
            .expect("premise: the record writes each new key")
            .to_owned();
        let edits = std::iter::once((
            "missing".to_owned(),
            text.replacen(&format!("{line}\n"), "", 1),
        ))
        .chain(values.iter().map(|value| {
            let edited = text.replacen(&line, &format!("{key}={value}"), 1);
            (format!("{value:?}"), edited)
        }));
        for (edit, edited) in edits {
            fs::write(&path, edited).unwrap();
            let expected = Err(format!("Format({key:?})"));
            let read = both_readers(&path);
            if read != [expected.clone(), expected] {
                wrong.push(format!("{key} {edit}: {read:?}"));
            }
        }
    }
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(wrong, Vec::<String>::new());
}

#[test]
fn a_file_of_format_3_or_6_answers_version_whatever_its_keys_and_a_bind_beside_it_names_both_formats()
 {
    let dir = scratch("other-format");
    let path = dir.join("mappings");
    let record = records().remove(1);
    record.write(&path).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    let without_new_keys: String = text
        .lines()
        .filter(|line| {
            !["nvme.kind=", "nvme.serial=", "nvme.pci="]
                .iter()
                .any(|key| line.starts_with(key))
        })
        .map(|line| format!("{line}\n"))
        .collect();
    let mut files = Vec::new();
    for (format, record) in [("format=3", 3), ("format=6", 6)] {
        files.push((record, text.replacen("format=4", format, 1)));
        files.push((record, without_new_keys.replacen("format=4", format, 1)));
        files.push((
            record,
            text.replacen("format=4", format, 1) + "nvme.later=1\n",
        ));
    }
    let build = super::MAPPINGS_VERSION;
    let mut wrong = Vec::new();
    for (record, file) in files {
        fs::write(&path, &file).unwrap();
        let read = both_readers(&path);
        let version = Err("Version".to_owned());
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        let manifest = Fixture::manifest_of(&binder.host);
        let other = binder.bind(&BindRequest {
            device: Some(DeviceRequest::ebs(VOLUME)),
            eni: None,
            posture: ALLOWLISTED,
            wc: &manifest,
            others: std::slice::from_ref(&dir),
        });
        let named = MappingsError::OtherVersion { record, build };
        let refused = format!("{other:?}") == format!("Err(Mappings({named:?}))");
        let still = untouched(&binder)
            && !mappings_path(&fixture.state_dir()).exists()
            && observed(&fixture, BDF).0.as_deref() == Some("nvme");
        if read != [version.clone(), version] || !refused || !still {
            wrong.push(format!("{file:?}: {read:?} {other:?} {still}"));
        }
    }
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(wrong, Vec::<String>::new());
}

/// Each pair gives the kind and PCI value recorded in the mappings file for an `IDENTITIES` row
/// whose serial is the volume ID.
const VOLUME_ID_BINDINGS: &str = include_str!("volume_id_bindings.json");

#[test]
fn the_volume_id_rows_are_the_recorded_kinds_and_pci_pairs() {
    let mut recorded: Vec<(String, String)> =
        serde_json::from_str(VOLUME_ID_BINDINGS).expect("the recorded pairs parse");
    let mut rows: Vec<(String, String)> = IDENTITIES
        .iter()
        .filter(|row| row.serial == SerialRule::VolumeId)
        .map(|row| (row.kind.name().to_owned(), format_pci(row.identity.pci)))
        .collect();
    recorded.sort();
    rows.sort();
    assert_eq!(rows, recorded);
    let stated: Vec<(String, String)> = IDENTITIES
        .iter()
        .filter(|row| row.serial == SerialRule::Stated)
        .map(|row| (row.kind.name().to_owned(), format_pci(row.identity.pci)))
        .filter(|pair| recorded.contains(pair))
        .collect();
    assert_eq!(
        stated,
        Vec::<(String, String)>::new(),
        "a row whose serial is stated holds no recorded pair"
    );
}

#[test]
fn a_disk_of_kind_nvme_is_refused_under_a_name_that_reads_as_a_range_and_bound_under_any_other() {
    let fixture = retyped(INSTANCE_MODEL, 0xcd01, STATED);
    let found = |volume: &'static str| {
        let device = DeviceRequest {
            kind: DeviceKind::Nvme,
            volume,
            serial: Some(STATED),
        };
        fixture.host.resolve(&device).map(|found| found.bdf)
    };
    // 14 digits, then the count of 2 to 8 and an index below it.
    for range in [
        "vol-0123456789abcd20",
        "vol-0123456789abcd21",
        "vol-0123456789abcd32",
        "vol-0123456789abcd43",
        "vol-0123456789abcd50",
        "vol-0123456789abcd87",
        "vol0123456789abcd21",
    ] {
        assert_eq!(found(range), Err(IdentityError::VolumeId), "{range}");
    }
    for whole in [
        "vol-0123456789abcd",
        "vol-0123456789abcd22",
        "vol-0123456789abcd88",
        "vol-0123456789abcd90",
        "vol-0123456789abcd1f",
        "vol-0123456789abcde21",
        "vol-0123456789abc21",
    ] {
        assert_eq!(found(whole), Ok(BDF.to_owned()), "{whole}");
    }
    let volume = retyped(EBS_MODEL, 0x8061, "vol0123456789abcde21");
    let device = DeviceRequest::stated(None, "vol-0123456789abcde21", None);
    assert_eq!(
        volume.host.resolve(&device).map(|found| found.bdf),
        Ok(BDF.to_owned()),
        "a volume ID of the provider that ends in a count and an index binds as before"
    );
}
