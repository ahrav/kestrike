use super::{operator_inputs, recorded_exclusion, reservation_inputs};
use crate::bind::authority_tests::Setup;
use crate::bind::{DeviceKind, NvmeBinding};
use crate::failover::records::Reach;
use crate::soak::bound::{OperatorInputError, operator_reservations, store_opened};
use crate::storage::device::Exclusion;

pub(in crate::soak) fn mapped(setup: &Setup, kind: DeviceKind, pci: (u16, u16)) -> NvmeBinding {
    let mut mappings = setup.lock.mappings().unwrap();
    let recorded = mappings.nvme.take().unwrap();
    let nvme = NvmeBinding {
        kind,
        pci,
        serial: match kind {
            DeviceKind::Ebs => crate::bind::serial_of(&recorded.volume).unwrap(),
            DeviceKind::Nvme | DeviceKind::Hdd => "AWS1F2E3D4C5B6A7980".into(),
        },
        ..recorded
    };
    mappings.nvme = Some(nvme.clone());
    mappings.write(&setup.state.join("mappings")).unwrap();
    nvme
}

fn fixture(name: &'static str) -> Result<String, OperatorInputError> {
    Ok(match name {
        "KESTRIKE_N_REG" => "3",
        "KESTRIKE_N_RESV" => "2",
        "KESTRIKE_T_REPORT" => "10",
        "KESTRIKE_T_PA" => "20",
        "KESTRIKE_N_RETRY" => "1",
        "KESTRIKE_SERVING_WINDOW_US" => "1000",
        "KESTRIKE_REPORT_PERIOD_US" => "100",
        "KESTRIKE_CLOCK_ERROR_US" => "0",
        _ => panic!("unknown fixture input"),
    }
    .to_owned())
}

fn without(
    absent: &'static [&'static str],
) -> impl Fn(&'static str) -> Result<String, OperatorInputError> {
    move |name| match absent.contains(&name) {
        true => Err(OperatorInputError::Missing(name)),
        false => fixture(name),
    }
}

const KINDS: [Option<Exclusion>; 4] = [
    Some(Exclusion::Reservations),
    Some(Exclusion::SingleReach(Reach::Instance)),
    Some(Exclusion::SingleReach(Reach::Attached)),
    None,
];

#[test]
fn both_reservation_inputs_present_give_the_baseline_s_limits_on_every_kind_with_no_mappings_read()
{
    let baseline = operator_reservations(fixture).unwrap();
    for kind in KINDS {
        let read = std::cell::Cell::new(false);
        let limits = operator_inputs(fixture, || {
            read.set(true);
            kind
        });
        assert_eq!(limits, Ok(Some(baseline)), "{kind:?}");
        assert!(!read.get(), "{kind:?}: the mappings stay unread");
    }
    for (name, value, refused) in [
        ("KESTRIKE_N_REG", "0", "KESTRIKE_N_REG"),
        ("KESTRIKE_N_REG", "32768", "KESTRIKE_N_REG"),
        (
            "KESTRIKE_T_REPORT",
            "0",
            "KESTRIKE_T_REPORT or KESTRIKE_T_PA",
        ),
    ] {
        let given = |field| match field == name {
            true => Ok(value.to_owned()),
            false => fixture(field),
        };
        assert_eq!(
            operator_inputs(given, || panic!("no mappings read")),
            Err(OperatorInputError::Invalid(refused)),
            "{name}={value}"
        );
    }
}

#[test]
fn one_reservation_input_absent_or_refused_goes_on_without_limits_on_single_reach_alone() {
    type Given = Box<dyn Fn(&'static str) -> Result<String, OperatorInputError>>;
    let set = |name: &'static str, value: &'static str| -> Given {
        Box::new(move |field| match field == name {
            true => Ok(value.to_owned()),
            false => fixture(field),
        })
    };
    let cases: [(&str, Given); 7] = [
        (
            "no KESTRIKE_N_RESV",
            Box::new(without(&["KESTRIKE_N_RESV"])),
        ),
        ("no KESTRIKE_T_PA", Box::new(without(&["KESTRIKE_T_PA"]))),
        (
            "neither",
            Box::new(without(&["KESTRIKE_N_RESV", "KESTRIKE_T_PA"])),
        ),
        ("KESTRIKE_N_RESV=3", set("KESTRIKE_N_RESV", "3")),
        ("KESTRIKE_N_RESV=x", set("KESTRIKE_N_RESV", "x")),
        ("KESTRIKE_T_PA=0", set("KESTRIKE_T_PA", "0")),
        ("KESTRIKE_T_PA=y", set("KESTRIKE_T_PA", "y")),
    ];
    for (name, given) in &cases {
        for kind in KINDS {
            let limits = operator_inputs(given, || kind);
            let expected = match kind {
                Some(Exclusion::SingleReach(_)) => Ok(None),
                Some(Exclusion::Reservations) | None => {
                    Err(operator_reservations(given).unwrap_err())
                }
            };
            assert_eq!(limits, expected, "{name} on {kind:?}");
        }
    }
}

#[test]
fn a_single_reach_run_keeps_both_baseline_rules_over_the_registrants_and_the_report_deadline() {
    let single = || Some(Exclusion::SingleReach(Reach::Instance));
    for (name, value, refused) in [
        (
            "KESTRIKE_N_REG",
            Some("0"),
            OperatorInputError::Invalid("KESTRIKE_N_REG"),
        ),
        (
            "KESTRIKE_N_REG",
            Some("32768"),
            OperatorInputError::Invalid("KESTRIKE_N_REG"),
        ),
        (
            "KESTRIKE_N_REG",
            Some("65536"),
            OperatorInputError::Invalid("KESTRIKE_N_REG"),
        ),
        (
            "KESTRIKE_N_REG",
            None,
            OperatorInputError::Missing("KESTRIKE_N_REG"),
        ),
        (
            "KESTRIKE_T_REPORT",
            Some("0"),
            OperatorInputError::Invalid("KESTRIKE_T_REPORT"),
        ),
        (
            "KESTRIKE_T_REPORT",
            Some("x"),
            OperatorInputError::Invalid("KESTRIKE_T_REPORT"),
        ),
        (
            "KESTRIKE_T_REPORT",
            None,
            OperatorInputError::Missing("KESTRIKE_T_REPORT"),
        ),
    ] {
        let given = |field| match (field == name, value) {
            (true, Some(value)) => Ok(value.to_owned()),
            (true, None) => Err(OperatorInputError::Missing(field)),
            (false, _) if field == "KESTRIKE_T_PA" => Err(OperatorInputError::Missing(field)),
            (false, _) => fixture(field),
        };
        assert_eq!(
            operator_inputs(given, single),
            Err(refused),
            "{name}={value:?}"
        );
    }
}

#[test]
fn the_report_fills_one_hugepage_at_the_same_registrant_count_with_and_without_the_reservation_inputs()
 {
    let single = || Some(Exclusion::SingleReach(Reach::Instance));
    for (registrants, fits) in [("32766", true), ("32767", false)] {
        let all = |field| match field {
            "KESTRIKE_N_REG" => Ok(registrants.to_owned()),
            field => fixture(field),
        };
        let unpaired = |field| match field {
            "KESTRIKE_T_PA" => Err(OperatorInputError::Missing(field)),
            field => all(field),
        };
        let refused = || Err(OperatorInputError::Invalid("KESTRIKE_N_REG"));
        let baseline = operator_inputs(all, || panic!("no mappings read"));
        let lone = operator_inputs(unpaired, single);
        match fits {
            true => {
                assert!(baseline.is_ok(), "{registrants} with KESTRIKE_T_PA");
                assert_eq!(lone, Ok(None), "{registrants} without KESTRIKE_T_PA");
            }
            false => {
                assert_eq!(baseline, refused(), "{registrants} with KESTRIKE_T_PA");
                assert_eq!(lone, refused(), "{registrants} without KESTRIKE_T_PA");
            }
        }
    }
}

#[test]
fn a_single_reach_file_behind_a_path_the_state_directory_rule_refuses_ends_with_the_baseline_s_refusal()
 {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::PermissionsExt;
    let setup = Setup::new();
    mapped(&setup, DeviceKind::Nvme, (0x1d0f, 0xcd01));
    let given = without(&["KESTRIKE_N_RESV"]);
    let refused = Err(OperatorInputError::Missing("KESTRIKE_N_RESV"));
    let path = setup.state.join("mappings");
    assert_eq!(
        reservation_inputs(&given, &path),
        Ok(None),
        "premise: the plain path reads single reach"
    );
    let held = std::fs::File::open(&setup.state).unwrap();
    let through = std::path::PathBuf::from(format!("/proc/self/fd/{}/mappings", held.as_raw_fd()));
    assert!(
        crate::bind::Mappings::read_regular(&through).is_ok_and(|read| read.nvme.is_some()),
        "premise: the link reaches the same file"
    );
    assert_eq!(
        reservation_inputs(&given, &through),
        refused,
        "through a directory link under /proc"
    );
    let mode = |mode| {
        std::fs::set_permissions(&setup.state, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    mode(0o755);
    let open = reservation_inputs(&given, &path);
    mode(0o700);
    assert_eq!(open, refused, "in a 0755 state directory");
    assert_eq!(reservation_inputs(&given, &path), Ok(None));
}

/// The first read of the mappings names a single-reach kind and the read under the lock names `ebs`: the run ends
/// with the reach refusal ahead of the store's bump, and the unrewritten file opens the store on single reach.
#[test]
fn mappings_rewritten_to_ebs_between_the_two_reads_end_with_the_reach_refusal_ahead_of_the_store() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let mut setup = crate::bind::authority_tests::Setup::new();
    let path = setup.state.join("mappings");
    let shared = setup.lock.mappings().unwrap();
    let recorded = shared.nvme.clone().unwrap();
    let mut single = shared.clone();
    single.nvme = Some(NvmeBinding {
        kind: DeviceKind::Nvme,
        pci: (0x1d0f, 0xcd01),
        serial: "AWS1F2E3D4C5B6A7980".into(),
        ..recorded
    });
    let given = |name| match name {
        "KESTRIKE_N_REG" => Ok("3".to_owned()),
        "KESTRIKE_T_REPORT" => Ok("10".to_owned()),
        name => Err(OperatorInputError::Missing(name)),
    };
    let host = setup.host().clone();
    let store = setup.state.join(crate::soak::STORE_DIR);
    single.write(&path).unwrap();
    assert_eq!(
        reservation_inputs(given, &path),
        Ok(None),
        "the first read names a single-reach kind"
    );
    shared.write(&path).unwrap();
    let refused = store_opened(&host, &mut setup.lock, None)
        .map(drop)
        .unwrap_err();
    assert!(
        refused.contains("SingleReachCheck::Reach reach=Shared"),
        "{refused}"
    );
    assert!(!store.exists(), "the refusal precedes the soak store");
    assert_eq!(
        reservation_inputs(given, &path),
        Err(OperatorInputError::Missing("KESTRIKE_N_RESV")),
        "the same inputs over the ebs file end with the baseline's refusal"
    );
    single.write(&path).unwrap();
    let (nvme, reach, opened, _) = store_opened(&host, &mut setup.lock, None).unwrap();
    assert_eq!((nvme.kind, reach), (DeviceKind::Nvme, Reach::Instance));
    assert_eq!(opened.read.read().value().reach, Reach::Instance);
    let mut unowned = single.clone();
    unowned.nvme = single.nvme.clone().map(|nvme| NvmeBinding {
        kind: DeviceKind::Hdd,
        pci: (0x1d0f, 0x8061),
        ..nvme
    });
    unowned.write(&path).unwrap();
    let refused = store_opened(&host, &mut setup.lock, None)
        .map(drop)
        .unwrap_err();
    assert!(refused.contains("does not attach"), "{refused}");
    assert!(!refused.contains("Shared"), "{refused}");
    let mut another = single.clone();
    another.nvme = single.nvme.clone().map(|nvme| NvmeBinding {
        pci: (0x1d0f, 0x8061),
        ..nvme
    });
    another.write(&path).unwrap();
    assert_eq!(
        recorded_exclusion(&crate::bind::Host::system(), &path),
        None,
        "premise: nvme on 1d0f:8061 names no ownership mechanism"
    );
    assert_eq!(
        reservation_inputs(given, &path),
        Err(OperatorInputError::Missing("KESTRIKE_N_RESV")),
        "an identity with no ownership mechanism ends with the baseline's refusal"
    );
    std::fs::write(&path, b"no mappings file").unwrap();
    assert_eq!(
        reservation_inputs(given, &path),
        Err(OperatorInputError::Missing("KESTRIKE_N_RESV")),
        "a file that records no kind ends with the baseline's refusal"
    );
}
