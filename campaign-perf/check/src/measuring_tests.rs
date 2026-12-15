use std::ffi::OsString;
use std::fs;
use std::os::unix::process::ExitStatusExt as _;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};

use crate::custody_tests::Scratch;
use crate::measuring::{
    Inputs, Options, UNSTOPPED, cell, hold, judged, measure_command, pinned, quarantined,
};
use crate::samples::Saturation;

const BOOT: &str = "0123abcd-0123-4567-89ab-0123456789ab";

const OTHER_BOOT: &str = "fedcba98-0123-4567-89ab-0123456789ab";

fn marked(root: &Path, run: &str, mark: &[u8]) {
    let state = root.join(run);
    fs::create_dir(&state).expect("made");
    fs::write(state.join(UNSTOPPED), mark).expect("written");
}

#[test]
fn a_stop_mark_of_this_boot_or_of_no_boot_holds_the_next_run_and_a_stale_one_passes() {
    let scratch = Scratch::new("marks");
    fs::write(scratch.0.join("device.lock"), b"").expect("written");
    fs::create_dir(scratch.0.join("clean")).expect("made");
    assert_eq!(quarantined(&scratch.0, BOOT), Ok(()));
    marked(&scratch.0, "stale", OTHER_BOOT.as_bytes());
    assert_eq!(quarantined(&scratch.0, BOOT), Ok(()));
    marked(&scratch.0, "current", BOOT.as_bytes());
    assert!(quarantined(&scratch.0, BOOT).is_err_and(|refusal| refusal.contains("reboot")));
    let scratch = Scratch::new("malformed");
    marked(&scratch.0, "malformed", b"no boot");
    assert!(quarantined(&scratch.0, BOOT).is_err());
    let scratch = Scratch::new("unread-boot");
    marked(&scratch.0, "stale", OTHER_BOOT.as_bytes());
    assert!(quarantined(&scratch.0, "").is_err());
}

#[test]
fn the_device_s_serial_must_equal_the_named_volume() {
    let scratch = Scratch::new("serial");
    let controller = scratch.0.join("nvme1n1/device");
    fs::create_dir_all(&controller).expect("made");
    fs::write(controller.join("serial"), "vol0123456789abcdef0  \n").expect("written");
    assert_eq!(
        pinned(&scratch.0, "/dev/nvme1n1", "vol0123456789abcdef0"),
        Ok(())
    );
    assert!(pinned(&scratch.0, "/dev/nvme1n1", "vol0fedcba9876543210").is_err());
    assert!(pinned(&scratch.0, "/dev/nvme1n1", "").is_err());
    assert!(pinned(&scratch.0, "/dev/nvme2n1", "vol0123456789abcdef0").is_err());
    assert!(pinned(&scratch.0, "/dev/../nvme1n1", "vol0123456789abcdef0").is_err());
}

const CLEAN: &str = "{\"form\":1,\"run\":\"r\"}\n\
{\"phase\":\"load\",\"begin_us\":1}\n{\"phase\":\"load\",\"end_us\":2}\n\
{\"phase\":\"steady\",\"begin_us\":3}\n{\"phase\":\"steady\",\"end_us\":4}\n\
{\"phase\":\"saturation\",\"begin_us\":5}\n[5,5,6,\"get\",1,8192,\"hit\"]\n{\"phase\":\"saturation\",\"end_us\":7}\n\
{\"phase\":\"restart\",\"begin_us\":8}\n{\"phase\":\"restart\",\"end_us\":9}\n\
{\"phase\":\"refill\",\"begin_us\":10}\n{\"phase\":\"refill\",\"end_us\":11}\n";

#[test]
fn an_exit_0_with_a_clean_samples_file_passes_and_one_with_none_is_unknown() {
    let scratch = Scratch::new("judged");
    let passed = ExitStatus::from_raw(0);
    assert!(judged("r", &scratch.0, passed).is_err_and(|reason| reason.contains("unknown")));
    fs::write(scratch.0.join("cell-samples"), CLEAN).expect("written");
    let counted = judged("r", &scratch.0, passed).expect("the run passes");
    assert_eq!((counted.gets, counted.hits), (1, 1));
}

#[test]
#[should_panic(expected = "the measure run r exited")]
fn a_measure_exit_other_than_0_fails_by_an_assertion_over_a_clean_file() {
    let scratch = Scratch::new("exited");
    fs::write(scratch.0.join("cell-samples"), CLEAN).expect("written");
    let _ = judged("r", &scratch.0, ExitStatus::from_raw(1 << 8));
}

#[test]
#[should_panic(expected = "get rows read error")]
fn an_exit_0_with_a_saturation_error_row_fails_by_an_assertion() {
    let scratch = Scratch::new("error-row");
    let text = CLEAN.replace("8192,\"hit\"", "8192,\"error\"");
    fs::write(scratch.0.join("cell-samples"), text).expect("written");
    let _ = judged("r", &scratch.0, ExitStatus::from_raw(0));
}

#[test]
fn the_cell_table_holds_the_fourteen_names_of_one_characterization_run() {
    let path = |text: &str| PathBuf::from(text);
    let (state, workload, tools, top, shape) = (
        path("/s/r"),
        path("/t/w.json"),
        path("/t/tools"),
        path("/t"),
        path("/t/s.json"),
    );
    let inputs = Inputs {
        name: "r",
        device: "/dev/nvme1n1",
        manifest: "/m",
        commit: "c",
        state: &state,
        workload: &workload,
        tools: &tools,
        top: &top,
        shape: &shape,
    };
    let options = Options {
        bytes: 4096,
        seed: 2,
        limit_s: 60,
    };
    let found = cell(&inputs, &options).expect("the table is made");
    let wanted = [
        ("RUN", "r"),
        ("CYCLE", "1"),
        ("DEVICE", "/dev/nvme1n1"),
        ("BYTES", "4096"),
        ("STATE", "/s/r"),
        ("LIMIT_S", "60"),
        ("WC_MANIFEST", "/m"),
        ("WORKLOAD", "/t/w.json"),
        ("SEED", "2"),
        ("COMMIT", "c"),
        ("TOOLS", "/t/tools"),
        ("TOP", "/t"),
        ("CLASS", "characterization"),
        ("SHAPE", "/t/s.json"),
    ]
    .map(|(name, value)| (format!("KESTRIKE_CELL_{name}"), value.to_owned()));
    assert_eq!(found, wanted);
}

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_owned).collect()
}

#[test]
fn the_three_options_read_in_any_order() {
    let options = Options::parse(&words("--seed 2 --limit-s 1800 --bytes 68719476736"));
    let read = Options {
        bytes: 68_719_476_736,
        seed: 2,
        limit_s: 1800,
    };
    assert_eq!(options, Ok(read));
}

#[test]
fn a_missing_repeated_unknown_or_malformed_option_is_refused() {
    for text in [
        "--bytes 1 --seed 1",
        "--bytes 1 --seed 1 --limit-s 1 --seed 2",
        "--bytes 1 --seed 1 --limit-s 1 --cycle 1",
        "--bytes 1 --seed 1 --limit-s",
        "--bytes +1 --seed 1 --limit-s 1",
        "--bytes 1 --seed -1 --limit-s 1",
        "--bytes 1 --seed 1 --limit-s 18446744073709551616",
    ] {
        assert!(Options::parse(&words(text)).is_err(), "{text}");
    }
}

#[test]
fn a_saturation_with_hits_and_no_error_row_holds() {
    let counted = Saturation {
        gets: 5,
        hits: 4,
        errors: 0,
        first_error: None,
    };
    hold("run", &counted);
}

#[test]
#[should_panic(expected = "1 of the saturation's 5 get rows read error, the first at line 9")]
fn an_error_get_row_of_the_saturation_fails_the_assertion() {
    let counted = Saturation {
        gets: 5,
        hits: 4,
        errors: 1,
        first_error: Some(9),
    };
    hold("run", &counted);
}

#[test]
#[should_panic(expected = "the saturation's 3 get rows hold no hit")]
fn a_saturation_with_no_hit_fails_the_assertion() {
    let counted = Saturation {
        gets: 3,
        hits: 0,
        errors: 0,
        first_error: None,
    };
    hold("run", &counted);
}

#[test]
fn the_measure_command_sets_the_cell_s_names_and_removes_every_inherited_one() {
    let cell = vec![
        ("KESTRIKE_CELL_RUN".to_owned(), "run".to_owned()),
        (
            "KESTRIKE_CELL_CLASS".to_owned(),
            "characterization".to_owned(),
        ),
    ];
    let inherited = ["KESTRIKE_CELL_TARGETS", "KESTRIKE_CELL_RUN", "PATH"].map(OsString::from);
    let command = measure_command(
        Path::new("/measure"),
        &cell,
        &[],
        inherited.into_iter(),
        Stdio::null(),
    );
    let envs: Vec<(String, Option<String>)> = command
        .get_envs()
        .map(|(name, value)| {
            let text = |text: &std::ffi::OsStr| text.to_string_lossy().into_owned();
            (text(name), value.map(text))
        })
        .collect();
    let wanted = [
        (
            "KESTRIKE_CELL_CLASS".to_owned(),
            Some("characterization".to_owned()),
        ),
        ("KESTRIKE_CELL_RUN".to_owned(), Some("run".to_owned())),
        ("KESTRIKE_CELL_TARGETS".to_owned(), None),
    ];
    assert_eq!(envs, wanted);
    let arguments: Vec<_> = command.get_args().collect();
    let case = "storage::device::spdk::hardware_tests::cell::measure::measure";
    assert_eq!(arguments, ["--ignored", "--exact", case, "--nocapture"]);
}

#[test]
fn the_measure_command_passes_the_caller_s_no_iommu_allowance_and_sets_none_unasked() {
    let name = "KESTRIKE_ALLOW_NO_IOMMU";
    let envs =
        |allowed: &[(String, OsString)], inherited: &[&str]| -> Vec<(String, Option<String>)> {
            let inherited = inherited.iter().map(OsString::from);
            let command = measure_command(
                Path::new("/measure"),
                &[],
                allowed,
                inherited,
                Stdio::null(),
            );
            command
                .get_envs()
                .map(|(name, value)| {
                    let text = |text: &std::ffi::OsStr| text.to_string_lossy().into_owned();
                    (text(name), value.map(text))
                })
                .collect()
        };
    let allowed = [(name.to_owned(), OsString::from("1"))];
    assert_eq!(
        envs(&allowed, &[name]),
        [(name.to_owned(), Some("1".to_owned()))]
    );
    assert_eq!(
        envs(&allowed, &[]),
        [(name.to_owned(), Some("1".to_owned()))]
    );
    assert!(envs(&[], &[]).is_empty());
}
