use std::ffi::OsString;
use std::fs;
use std::io::{BufRead as _, BufReader, BufWriter};
use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
use std::os::unix::process::ExitStatusExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::Duration;

use crate::custody::Lock;
use crate::custody_tests::{Scratch, repository, script, stranger};
use crate::inputs::{Kind, SHAPE, WORKLOAD};
use crate::measuring::{
    BASE, CACHE, GATE, Gate, Host, Inputs, MAX_LIMIT_S, Named, Options, RECORD, ROOM, UNSTOPPED,
    admitted, cell, contract, hold, judged, made, measure_command, node, pinned, placed,
    private_dir, recorded, room, status, verified,
};
use crate::record::{Launched, RECORD as CELL_RECORD};
use crate::samples::Saturation;
use crate::tree::tree_id;

const BENCH: &str = "campaign-perf/bench";

const DISK_BENCH: &str = "campaign-perf/nvme/bench";

const BOOT: &str = "0123abcd-0123-4567-89ab-0123456789ab";

const OTHER_BOOT: &str = "fedcba98-0123-4567-89ab-0123456789ab";

fn user() -> u32 {
    crate::custody::user().expect("this process's user reads")
}

fn quarantined(root: &Path, boot: &str) -> Result<(), String> {
    crate::measuring::quarantined(root, boot, user())
}

fn quarantined_by(root: &Path, ahead: &mut dyn FnMut(&Path)) -> Result<(), String> {
    crate::measuring::quarantined_by(root, BOOT, user(), ahead)
}

fn run_dir(root: &Path, run: &str) -> PathBuf {
    let state = root.join(run);
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&state)
        .expect("made");
    state
}

fn marked(root: &Path, run: &str, mark: &[u8]) {
    let state = run_dir(root, run);
    fs::write(state.join(UNSTOPPED), mark).expect("written");
}

#[test]
fn a_stop_mark_of_this_boot_or_of_no_boot_holds_the_next_run_and_a_stale_one_passes() {
    let scratch = Scratch::new("marks");
    fs::write(scratch.0.join("device.lock"), b"").expect("written");
    run_dir(&scratch.0, "clean");
    assert_eq!(quarantined(&scratch.0, BOOT), Ok(()));
    marked(&scratch.0, "stale", OTHER_BOOT.as_bytes());
    assert_eq!(quarantined(&scratch.0, BOOT), Ok(()));
    marked(&scratch.0, "current", BOOT.as_bytes());
    assert!(quarantined(&scratch.0, BOOT).is_err_and(|refusal| refusal.contains("reboot")));
    let scratch = Scratch::new("malformed");
    marked(&scratch.0, "malformed", b"no boot");
    let archived = |refusal: String| refusal.contains("archive and removal of its run directory");
    assert!(quarantined(&scratch.0, BOOT).is_err_and(archived));
    let scratch = Scratch::new("unread-boot");
    marked(&scratch.0, "stale", OTHER_BOOT.as_bytes());
    assert!(quarantined(&scratch.0, "").is_err());
    let scratch = Scratch::new("upper-boot");
    marked(&scratch.0, "upper", OTHER_BOOT.to_uppercase().as_bytes());
    assert!(quarantined(&scratch.0, BOOT).is_err());
    let scratch = Scratch::new("mark-kind");
    let state = run_dir(&scratch.0, "odd");
    fs::create_dir(state.join(UNSTOPPED)).expect("a directory stands at the mark's name");
    assert!(quarantined(&scratch.0, BOOT).is_err());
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
    assert!(pinned(&scratch.0, "/dev/nvme1n1", "vol0123456789abcdef").is_err());
    assert!(pinned(&scratch.0, "/dev/nvme2n1", "vol0123456789abcdef0").is_err());
    let blank = scratch.0.join("nvme3n1/device");
    fs::create_dir_all(&blank).expect("made");
    fs::write(blank.join("serial"), "  \n").expect("written");
    assert!(pinned(&scratch.0, "/dev/nvme3n1", "").is_err());
    let inner = scratch.0.join("inner");
    fs::create_dir(&inner).expect("made");
    assert!(inner.join("../nvme1n1/device/serial").is_file());
    assert!(pinned(&inner, "/dev/../nvme1n1", "vol0123456789abcdef0").is_err());
    assert_eq!(node("/dev/nvme1n1"), Ok("nvme1n1"));
    for device in [
        "/dev/",
        "/dev/nvme1n1/",
        "/dev/nvme1.n1",
        "/dev/../nvme1n1",
        "/sys/nvme1n1",
        "nvme1n1",
    ] {
        assert!(node(device).is_err(), "{device}");
    }
}

const CLEAN: &str = "{\"form\":1,\"kind\":\"ebs\",\"seed\":3,\"workload_sha256\":\"ab\",\"run\":\"r\"}\n\
{\"phase\":\"load\",\"begin_us\":1}\n{\"phase\":\"load\",\"end_us\":2}\n\
{\"phase\":\"steady\",\"begin_us\":3}\n{\"phase\":\"steady\",\"end_us\":4}\n\
{\"phase\":\"saturation\",\"begin_us\":5}\n[5,5,6,\"get\",1,8192,\"hit\"]\n{\"phase\":\"saturation\",\"end_us\":7}\n\
{\"phase\":\"restart\",\"begin_us\":8}\n{\"phase\":\"restart\",\"end_us\":9}\n\
{\"phase\":\"refill\",\"begin_us\":10}\n{\"phase\":\"refill\",\"end_us\":11}\n";

fn launched() -> Launched {
    Launched {
        run: "r".to_owned(),
        kind: Kind::Ebs,
        seed: 3,
        workload_sha256: "ab".to_owned(),
        shape_sha256: "cd".to_owned(),
        compare: "whole",
        executable_sha256: "ef".to_owned(),
    }
}

fn record_of(samples: &str) -> String {
    let digest = crate::sha256::hex(samples.as_bytes());
    format!(
        "{{\"form\":1,\"exit\":0,\"compare\":\"whole\",\"clock\":\"scripted\",\"run\":\"r\",\"kind\":\"ebs\",\"seed\":3,\"workload_sha256\":\"ab\",\"shape\":{{\"sha256\":\"cd\"}},\"executable_sha256\":\"ef\",\"samples_sha256\":\"{digest}\"}}\n"
    )
}

fn kept(state: &Path, samples: &str) {
    fs::write(state.join("cell-samples"), samples).expect("written");
    fs::write(state.join(CELL_RECORD), record_of(samples)).expect("written");
}

#[test]
fn an_exit_0_with_a_clean_samples_file_passes_and_one_with_none_is_unknown() {
    let scratch = Scratch::new("judged");
    let passed = ExitStatus::from_raw(0);
    assert!(
        judged(&launched(), &scratch.0, passed).is_err_and(|reason| reason.contains("unknown"))
    );
    kept(&scratch.0, CLEAN);
    let counted = judged(&launched(), &scratch.0, passed).expect("the run passes");
    assert_eq!((counted.gets, counted.hits), (1, 1));
    let changed = CLEAN.replace("[5,5,6,", "[5,5,7,");
    fs::write(scratch.0.join("cell-samples"), changed).expect("written");
    let refusal = judged(&launched(), &scratch.0, passed).expect_err("another file");
    let wanted = "cell-samples: other bytes than the record states";
    assert!(
        refusal.contains("unknown") && refusal.ends_with(wanted),
        "{refusal}"
    );
    let other = CLEAN.replace("\"kind\":\"ebs\"", "\"kind\":\"nvme\"");
    kept(&scratch.0, &other);
    let refusal = judged(&launched(), &scratch.0, passed).expect_err("another kind's samples");
    let wanted = "cell-samples: line 1 of the samples file: a header of another launch";
    assert!(
        refusal.contains("unknown") && refusal.ends_with(wanted),
        "{refusal}"
    );
    let (record, aside) = (scratch.0.join(CELL_RECORD), scratch.0.join("aside"));
    fs::write(scratch.0.join("cell-samples"), CLEAN).expect("written");
    fs::rename(&record, &aside).expect("moved");
    std::os::unix::fs::symlink(&aside, &record).expect("linked");
    let refusal = judged(&launched(), &scratch.0, passed).expect_err("a linked record");
    let wanted = "cell-record: it is no regular file";
    assert!(
        refusal.contains("unknown") && refusal.ends_with(wanted),
        "{refusal}"
    );
    fs::remove_file(&record).expect("removed");
    let refusal = judged(&launched(), &scratch.0, passed).expect_err("no record");
    assert!(
        refusal.contains("unknown") && refusal.contains(CELL_RECORD),
        "{refusal}"
    );
}

#[test]
fn an_exit_0_with_a_fifo_in_the_samples_file_s_place_is_unknown_with_no_wait_for_a_writer() {
    let scratch = Scratch::new("judged-fifo");
    let made = Command::new("mkfifo")
        .arg(scratch.0.join("cell-samples"))
        .status();
    assert!(made.expect("mkfifo starts").success());
    fs::write(scratch.0.join(CELL_RECORD), record_of("")).expect("written");
    let (sender, receiver) = std::sync::mpsc::channel();
    let state = scratch.0.clone();
    std::thread::spawn(move || sender.send(judged(&launched(), &state, ExitStatus::from_raw(0))));
    let ended = receiver.recv_timeout(Duration::from_secs(10));
    let refusal = ended
        .expect("the read ends with no writer")
        .expect_err("a FIFO is refused");
    assert!(refusal.contains("its outcome is unknown"), "{refusal}");
    assert!(refusal.contains("no regular file"), "{refusal}");
}

#[test]
fn an_exit_0_with_a_record_that_states_no_digest_beside_a_readable_samples_file_is_unknown() {
    let scratch = Scratch::new("undated");
    let digest = crate::sha256::hex(CLEAN.as_bytes());
    let digest = format!(",\"samples_sha256\":\"{digest}\"");
    for stated in ["", ",\"samples_sha256\":null"] {
        kept(&scratch.0, CLEAN);
        let record = record_of(CLEAN);
        assert_eq!(record.matches(&digest).count(), 1, "{record}");
        let record = record.replace(&digest, stated);
        fs::write(scratch.0.join(CELL_RECORD), record).expect("written");
        let ended = judged(&launched(), &scratch.0, ExitStatus::from_raw(0));
        let refusal = ended.expect_err("a record with no digest is refused");
        let wanted = "cell-record: the record states no digest of the samples file";
        assert!(
            refusal.contains("unknown") && refusal.ends_with(wanted),
            "{stated:?}: {refusal}"
        );
    }
}

#[test]
fn a_measure_exit_other_than_0_fails_by_an_assertion_over_a_clean_file() {
    let scratch = Scratch::new("exited");
    kept(&scratch.0, CLEAN);
    let record = record_of(CLEAN).replace("\"exit\":0", "\"exit\":1");
    fs::write(scratch.0.join(CELL_RECORD), record).expect("written");
    for code in [1, 3, 101] {
        let state = scratch.0.clone();
        let exited = ExitStatus::from_raw(code << 8);
        let ended = std::panic::catch_unwind(move || judged(&launched(), &state, exited));
        let refusal = ended.expect_err("the assertion on the exit");
        let said = refusal.downcast_ref::<String>().expect("a message");
        let wanted = format!("the measure run r exited exit status: {code}; its records stand in ");
        assert!(said.starts_with(&wanted), "{code}: {said}");
    }
}

#[test]
fn an_exit_1_fails_by_the_assertion_beside_no_record_and_beside_a_record_of_exit_0_of_another_run()
{
    let scratch = Scratch::new("exited-unrecorded");
    let other = record_of(CLEAN).replace("\"run\":\"r\"", "\"run\":\"s\"");
    assert_ne!(other, record_of(CLEAN));
    for (sampled, record) in [(false, None), (true, None), (true, Some(other))] {
        if sampled {
            fs::write(scratch.0.join("cell-samples"), CLEAN).expect("written");
        }
        if let Some(record) = &record {
            fs::write(scratch.0.join(CELL_RECORD), record).expect("written");
        }
        let state = scratch.0.clone();
        let exited = ExitStatus::from_raw(1 << 8);
        let ended = std::panic::catch_unwind(move || judged(&launched(), &state, exited));
        let refusal = ended.expect_err("the assertion");
        let said = refusal.downcast_ref::<String>().expect("a message");
        let wanted = "the measure run r exited exit status: 1; its records stand in ";
        assert!(said.starts_with(wanted), "{sampled} {record:?}: {said}");
    }
}

#[test]
fn an_exit_other_than_0_over_a_record_of_exit_0_an_exit_2_and_a_signal_s_end_are_unknown() {
    let scratch = Scratch::new("unknown-ends");
    kept(&scratch.0, CLEAN);
    for (raw, end) in [
        (1 << 8, "exited exit status: 1 over its record of exit 0"),
        (3 << 8, "exited exit status: 3 over its record of exit 0"),
        (2 << 8, "exited 2, its refusal ahead of a run"),
        (9, "ended with signal: 9 (SIGKILL)"),
    ] {
        let ended = judged(&launched(), &scratch.0, ExitStatus::from_raw(raw));
        let refusal = ended.expect_err("the outcome is unknown");
        let wanted = format!("the measure run r {end}, and its outcome is unknown");
        assert!(refusal.starts_with(&wanted), "{refusal}");
    }
    fs::write(scratch.0.join("cell-samples"), refused_get()).expect("written");
    let ended = judged(&launched(), &scratch.0, ExitStatus::from_raw(1 << 8));
    let refusal = ended.expect_err("samples of other bytes than the record states prove nothing");
    let wanted = "the measure run r exited exit status: 1 over its record of exit 0";
    assert!(refusal.starts_with(wanted), "{refusal}");
}

#[test]
fn an_exit_101_or_127_beside_no_record_of_this_launch_is_unknown_and_its_reason_keeps_the_status() {
    let scratch = Scratch::new("unknown-unrecorded");
    let refused = record_of(CLEAN).replace("\"exit\":0", "\"exit\":1");
    let other = refused.replace("\"run\":\"r\"", "\"run\":\"s\"");
    assert_ne!(other, refused);
    for (code, record) in [(101, None), (127, None), (101, Some(other))] {
        if let Some(record) = &record {
            fs::write(scratch.0.join(CELL_RECORD), record).expect("written");
        }
        let ended = judged(&launched(), &scratch.0, ExitStatus::from_raw(code << 8));
        let refusal = ended.expect_err("the outcome is unknown");
        let wanted = format!(
            "the measure run r exited exit status: {code}, a status that the measure names for no end"
        );
        assert!(refusal.starts_with(&wanted), "{record:?}: {refusal}");
    }
}

fn refused_get() -> String {
    let hit = "[5,5,6,\"get\",1,8192,\"hit\"]\n";
    assert_eq!(CLEAN.matches(hit).count(), 1);
    CLEAN.replace(hit, &format!("{hit}[6,6,7,\"get\",2,8192,\"refused\"]\n"))
}

#[test]
fn an_exit_1_or_3_over_a_record_of_exit_0_fails_by_the_assertion_where_the_record_s_samples_hold_a_refused_or_mismatched_get()
 {
    let scratch = Scratch::new("unknown-refused");
    let steady = "{\"phase\":\"steady\",\"begin_us\":3}\n";
    assert_eq!(CLEAN.matches(steady).count(), 1);
    let row = format!("{steady}[3,3,4,\"get\",2,8192,\"mismatched\"]\n");
    let mismatched = CLEAN.replace(steady, &row);
    let refused = "the measure run r: 1 of the saturation's 2 get rows read refused or miss";
    let unequal =
        "the measure run r: 1 get rows read mismatched, the first at line 5 of its samples file";
    for (samples, code, wanted) in [
        (refused_get(), 1, refused),
        (refused_get(), 3, refused),
        (mismatched, 1, unequal),
    ] {
        kept(&scratch.0, &samples);
        let state = scratch.0.clone();
        let exited = ExitStatus::from_raw(code << 8);
        let ended = std::panic::catch_unwind(move || judged(&launched(), &state, exited));
        let refusal = ended.expect_err("the assertion on the rows");
        let said = refusal.downcast_ref::<String>().map(String::as_str);
        assert_eq!(said, Some(wanted), "exit {code}");
    }
}

#[test]
#[should_panic(expected = "get rows read error")]
fn an_exit_0_with_a_saturation_error_row_fails_by_an_assertion() {
    let scratch = Scratch::new("error-row");
    let text = CLEAN.replace("8192,\"hit\"", "8192,\"error\"");
    kept(&scratch.0, &text);
    let _ = judged(&launched(), &scratch.0, ExitStatus::from_raw(0));
}

#[test]
fn the_cell_table_holds_seventeen_names_of_a_run_and_three_more_of_a_local_disk() {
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
        volume: "vol0123456789abcdef0",
        manifest: "/m",
        commit: "c",
        state: &state,
        workload: &workload,
        tools: &tools,
        top: &top,
        shape: &shape,
        kind: Kind::Ebs,
    };
    let options = Options {
        inputs: BENCH.to_owned(),
        bytes: 4096,
        seed: 2,
        limit_s: 60,
        whole: false,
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
        ("ADMITTED_SERIAL", "vol0123456789abcdef0"),
        ("CLOCK", "scripted"),
        ("COMPARE", "whole"),
    ]
    .map(|(name, value)| (format!("KESTRIKE_CELL_{name}"), value.to_owned()));
    assert_eq!(found, wanted);
    let disk = Inputs {
        kind: Kind::Nvme,
        ..inputs
    };
    let found = cell(&disk, &options).expect("the table is made");
    let local = [
        ("VOLUME", CACHE),
        ("SERIAL", "vol0123456789abcdef0"),
        ("KIND", "nvme"),
    ]
    .map(|(name, value)| (format!("KESTRIKE_CELL_{name}"), value.to_owned()));
    let compare = |word: &str| [("KESTRIKE_CELL_COMPARE".to_owned(), word.to_owned())];
    let common = &wanted[..16];
    assert_eq!(found, [common, &compare("edges"), &local].concat());
    let whole = Options {
        whole: true,
        ..options
    };
    let found = cell(&disk, &whole).expect("the table is made");
    assert_eq!(found, [common, &compare("whole"), &local].concat());
}

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_owned).collect()
}

#[test]
fn the_four_options_read_in_any_order() {
    let text = "--seed 2 --limit-s 1800 --inputs campaign-perf/nvme/bench --bytes 68719476736";
    let options = Options::parse(&words(text));
    let read = Options {
        inputs: "campaign-perf/nvme/bench".to_owned(),
        bytes: 68_719_476_736,
        seed: 2,
        limit_s: 1800,
        whole: false,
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
        "--bytes 1 --seed 1 --limit-s 0",
        "--bytes 1 --seed 1 --limit-s 604801",
        "--bytes 1 --seed 1 --limit-s 18446744073709551615",
    ] {
        let text = format!("--inputs a {text}");
        assert!(Options::parse(&words(&text)).is_err(), "{text}");
    }
    let longest = format!("--bytes 1 --seed 1 --limit-s {MAX_LIMIT_S}");
    assert!(Options::parse(&words(&longest)).is_err(), "no directory");
    for refused in [
        "--inputs a --compare",
        "--inputs a --compare edges",
        "--inputs a --compare whole --compare whole",
        "--inputs",
        "--inputs /a",
        "--inputs ../a",
        "--inputs a --inputs a",
    ] {
        let text = format!("{longest} {refused}");
        assert!(Options::parse(&words(&text)).is_err(), "{text}");
    }
    let read = |text: &str| Options::parse(&words(&format!("--inputs a {longest} {text}")));
    let whole = |text: &str| read(text).map(|options| options.whole);
    assert_eq!((whole(""), whole("--compare whole")), (Ok(false), Ok(true)));
}

#[test]
fn a_saturation_of_hits_alone_holds() {
    let counted = Saturation {
        gets: 5,
        hits: 5,
        errors: 0,
        first_error: None,
        ..Saturation::default()
    };
    hold("run", &counted);
}

#[test]
#[should_panic(expected = "1 of the saturation's 5 get rows read refused or miss")]
fn a_refused_or_missed_get_row_of_the_saturation_fails_the_assertion() {
    let counted = Saturation {
        gets: 5,
        hits: 4,
        errors: 0,
        first_error: None,
        ..Saturation::default()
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
        ..Saturation::default()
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
        ..Saturation::default()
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
        Kind::Ebs,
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
}

#[test]
fn each_kind_starts_its_own_word_of_the_measure() {
    for (kind, word) in [
        (Kind::Ebs, "measure"),
        (Kind::Nvme, "kinds-measure"),
        (Kind::Hdd, "kinds-measure"),
    ] {
        let measure = Path::new("/measure");
        let command = measure_command(measure, kind, &[], &[], std::iter::empty(), Stdio::null());
        assert_eq!(command.get_program(), measure);
        assert_eq!(command.get_args().collect::<Vec<_>>(), [word]);
    }
}

#[test]
fn the_measure_command_passes_the_caller_s_no_iommu_allowance_and_sets_none_unasked() {
    let name = "KESTRIKE_ALLOW_NO_IOMMU";
    let envs =
        |allowed: &[(String, OsString)], inherited: &[&str]| -> Vec<(String, Option<String>)> {
            let inherited = inherited.iter().map(OsString::from);
            let command = measure_command(
                Path::new("/measure"),
                Kind::Ebs,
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

#[test]
fn a_state_root_at_a_place_the_cell_reserves_is_refused() {
    for root in [
        "/run/campaign",
        "/var/run/campaign",
        "/var/lib/kestrike-cell",
        "/var/lib/kestrike-cell/state",
        "/var/lib/.kestrike-cell.staging.42",
        "/var/lib/.kestrike-cell.staging.42/state",
        "/var/lib",
        "/var",
        "/",
    ] {
        assert!(placed(Path::new(root)).is_err(), "{root}");
    }
    for root in [
        "/srv/campaign-perf",
        "/var/lib/campaign-perf",
        "/var/lib/kestrike-cells",
    ] {
        assert_eq!(placed(Path::new(root)), Ok(()), "{root}");
    }
}

fn sys_with(scratch: &Scratch, serial: &str) -> PathBuf {
    let sys = scratch.0.join("sys");
    fs::create_dir_all(sys.join("nvme1n1/device")).expect("made");
    fs::write(sys.join("nvme1n1/device/serial"), format!("{serial}\n")).expect("written");
    sys
}

fn gate<'a>(root: &'a Path, sys: &'a Path, wait: Duration) -> Gate<'a> {
    Gate {
        root,
        sys,
        device: "/dev/nvme1n1",
        volume: "vol0123456789abcdef0",
        wait,
        boot: BOOT,
        room: 1,
        user: user(),
    }
}

#[test]
fn the_gate_waits_on_the_lock_before_it_reads_the_device_s_serial() {
    let scratch = Scratch::new("gate-order");
    let root = run_dir(&scratch.0, "root");
    let sys = sys_with(&scratch, "vol0fedcba9876543210");
    let held = Lock::take(&root.join(GATE), Duration::ZERO).expect("taken");
    let waited = admitted(&gate(&root, &sys, Duration::from_millis(300)))
        .err()
        .expect("the lock is held");
    assert!(waited.contains("another holder held"), "{waited}");
    drop(held);
    let pinned = admitted(&gate(&root, &sys, Duration::from_secs(30)))
        .err()
        .expect("the serial names another volume");
    assert!(pinned.contains("names otherwise"), "{pinned}");
    let full = Gate {
        room: u64::MAX,
        ..gate(&root, &sys, Duration::from_secs(30))
    };
    let pinned = admitted(&full).err().expect("the serial is read first");
    assert!(pinned.contains("names otherwise"), "{pinned}");
    marked(&root, "current", BOOT.as_bytes());
    let marked = admitted(&gate(&root, &sys, Duration::from_secs(30)))
        .err()
        .expect("the mark is read ahead of the serial");
    assert!(marked.contains("reboot"), "{marked}");
    let serial = Scratch::new("gate-serial");
    let sys = sys_with(&serial, "vol0123456789abcdef0");
    let marked = admitted(&gate(&root, &sys, Duration::from_secs(30)))
        .err()
        .expect("the mark holds the run");
    assert!(marked.contains("reboot"), "{marked}");
    fs::remove_file(root.join("current").join(UNSTOPPED)).expect("removed");
    let full = Gate {
        room: u64::MAX,
        ..gate(&root, &sys, Duration::from_secs(30))
    };
    let refusal = admitted(&full).err().expect("the root holds too few bytes");
    assert!(refusal.contains("archive and remove"), "{refusal}");
    assert!(admitted(&gate(&root, &sys, Duration::from_secs(30))).is_ok());
}

#[test]
fn the_gate_waits_at_most_two_minutes_inside_the_run_s_limit() {
    assert_eq!(crate::measuring::gate_wait(5400), Duration::from_secs(120));
    assert_eq!(crate::measuring::gate_wait(30), Duration::from_secs(30));
}

#[test]
fn the_gate_verify_enters_holds_the_host_s_facts_and_a_wait_of_two_minutes_at_most() {
    let host = Host {
        vars: Vec::new(),
        sys: PathBuf::from("/sys-of-the-host"),
        boot: BOOT.to_owned(),
        room: 7,
    };
    let limit = |limit_s| Options {
        inputs: BENCH.to_owned(),
        bytes: 4096,
        seed: 1,
        limit_s,
        whole: false,
    };
    let root = Path::new("/state-root");
    let gate = host.gate(
        root,
        "/dev/nvme1n1",
        "vol0123456789abcdef0",
        &limit(5400),
        3,
    );
    assert_eq!(gate.wait, Duration::from_secs(120));
    assert_eq!((gate.root, gate.sys), (root, Path::new("/sys-of-the-host")));
    assert_eq!(
        (gate.device, gate.volume),
        ("/dev/nvme1n1", "vol0123456789abcdef0")
    );
    assert_eq!((gate.boot, gate.room, gate.user), (BOOT, 7, 3));
    let short = host.gate(root, "/dev/nvme1n1", "vol0123456789abcdef0", &limit(30), 3);
    assert_eq!(short.wait, Duration::from_secs(30));
}

#[test]
fn a_root_with_too_few_free_bytes_is_refused() {
    let scratch = Scratch::new("room");
    assert_eq!(room(&scratch.0, 1), Ok(()));
    let refusal = room(&scratch.0, u64::MAX).expect_err("too few bytes");
    assert!(refusal.contains("archive and remove"), "{refusal}");
}

#[test]
fn the_host_verify_reads_is_this_machine_s_with_room_for_nine_gib() {
    let host = Host::read().expect("the host reads");
    assert_eq!(host.sys, Path::new("/sys/block"));
    assert_eq!(ROOM, 9 << 30);
    assert_eq!(host.room, ROOM);
    let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id").expect("the boot id reads");
    assert_eq!(host.boot, boot.trim_end());
    assert_eq!(host.boot.len(), 36);
    assert_eq!(host.vars, std::env::vars_os().collect::<Vec<_>>());
}

#[test]
fn a_link_at_an_input_s_name_is_refused() {
    let scratch = Scratch::new("linked-input");
    laid_contract(&scratch.0);
    let bench = scratch.0.join(BENCH);
    assert!(contract(&scratch.0, BENCH, None).is_ok());
    for name in [SHAPE, WORKLOAD] {
        let kept = scratch.0.join("kept.json");
        fs::rename(bench.join(name), &kept).expect("moved");
        std::os::unix::fs::symlink(&kept, bench.join(name)).expect("linked");
        let refusal = contract(&scratch.0, BENCH, None).err().expect("refused");
        let wanted = format!("{name} is no regular file");
        assert!(refusal.contains(&wanted), "{refusal}");
        fs::rename(&kept, bench.join(name)).expect("moved back");
    }
    let outside = Scratch::new("linked-outside");
    laid_contract(&outside.0);
    let linked = scratch.0.join("campaign-perf/nvme");
    std::os::unix::fs::symlink(outside.0.join("campaign-perf"), &linked).expect("linked");
    assert!(scratch.0.join(DISK_BENCH).join(WORKLOAD).is_file());
    let refusal = contract(&scratch.0, DISK_BENCH, None).err();
    let refusal = refusal.expect("a linked directory is refused");
    let wanted = format!("{} is no directory", linked.display());
    assert_eq!(refusal, wanted);
}

#[test]
fn the_kind_of_a_run_is_the_one_its_directory_s_workload_states() {
    let scratch = Scratch::new("kinds");
    laid_contract(&scratch.0);
    let disk = scratch.0.join(DISK_BENCH);
    fs::create_dir_all(&disk).expect("made");
    fs::write(disk.join(SHAPE), b"{}\n").expect("written");
    let workload = disk.join(WORKLOAD);
    fs::write(&workload, b"{\"kind\": \"nvme\"}\n").expect("written");
    let of = |inputs: &str| contract(&scratch.0, inputs, None).map(|found| found.kind);
    assert_eq!(of(BENCH), Ok(Kind::Ebs));
    assert_eq!(of(DISK_BENCH), Ok(Kind::Nvme));
    fs::write(&workload, b"{\"kind\": \"hdd\"}\n").expect("written");
    assert_eq!(of(DISK_BENCH), Ok(Kind::Hdd));
    for (text, part) in [
        (
            "{\"kind\": \"io2\"}",
            "the workload's kind is \"io2\", and a unit runs ebs, nvme or hdd",
        ),
        ("{}", "no kind"),
        ("{\"kind\": \"nvme\"", "not closed"),
        ("{\"kind\": \"nvme\", \"kind\": \"ebs\"}", "stands twice"),
    ] {
        fs::write(&workload, text).expect("written");
        let refusal = of(DISK_BENCH).expect_err("refused");
        assert!(refusal.contains(part), "{text}: {refusal}");
    }
    let stated = "{\"kind\": \"nvme\"}";
    let padded = |bytes: usize| format!("{stated}{}", " ".repeat(bytes - stated.len()));
    fs::write(&workload, padded(1 << 20)).expect("written");
    assert_eq!(
        of(DISK_BENCH),
        Ok(Kind::Nvme),
        "a file of the limit's bytes"
    );
    fs::write(&workload, padded((1 << 20) + 1)).expect("written");
    let refusal = of(DISK_BENCH).expect_err("refused");
    assert!(refusal.contains("passes 1048576 bytes"), "{refusal}");
}

#[test]
fn a_link_or_a_stray_file_in_the_state_root_is_refused() {
    let scratch = Scratch::new("stray");
    let root = run_dir(&scratch.0, "root");
    let outside = run_dir(&scratch.0, "outside");
    marked(&outside, "current", BOOT.as_bytes());
    std::os::unix::fs::symlink(outside.join("current"), root.join("linked")).expect("linked");
    let refusal = quarantined(&root, BOOT).expect_err("the link is refused");
    assert!(refusal.contains("no run directory"), "{refusal}");
    fs::remove_file(root.join("linked")).expect("removed");
    fs::write(root.join(GATE), b"").expect("written");
    assert_eq!(quarantined(&root, BOOT), Ok(()));
    fs::write(root.join("archive.tar"), b"").expect("written");
    assert!(quarantined(&root, BOOT).is_err());
    fs::remove_file(root.join("archive.tar")).expect("removed");
}

#[test]
fn a_run_directory_others_may_write_is_refused_whatever_its_mark() {
    let scratch = Scratch::new("shared-run");
    let root = run_dir(&scratch.0, "root");
    marked(&root, "stale", OTHER_BOOT.as_bytes());
    assert_eq!(quarantined(&root, BOOT), Ok(()));
    fs::set_permissions(root.join("stale"), fs::Permissions::from_mode(0o777)).expect("mode");
    let refusal = quarantined(&root, BOOT).expect_err("refused");
    assert!(refusal.contains("root or this user alone"), "{refusal}");
    fs::set_permissions(root.join("stale"), fs::Permissions::from_mode(0o755)).expect("mode");
    assert_eq!(quarantined(&root, BOOT), Ok(()));
    fs::set_permissions(root.join("stale"), fs::Permissions::from_mode(0o770)).expect("mode");
    let refusal = quarantined(&root, BOOT).expect_err("its group may write it");
    assert!(refusal.contains("root or this user alone"), "{refusal}");
    fs::set_permissions(root.join("stale"), fs::Permissions::from_mode(0o755)).expect("mode");
    let stranger = stranger(&root.join("stale"));
    let refusal = crate::measuring::quarantined(&root, BOOT, stranger).expect_err("refused");
    assert!(refusal.contains("root or this user alone"), "{refusal}");
}

#[test]
fn a_mark_read_through_another_file_than_the_one_typed_is_refused() {
    let scratch = Scratch::new("swapped");
    let (first, second) = (scratch.0.join("first"), scratch.0.join("second"));
    fs::write(&first, OTHER_BOOT).expect("written");
    fs::write(&second, OTHER_BOOT).expect("written");
    let typed = fs::symlink_metadata(&first).expect("read");
    let refusal = crate::custody::read_held(&second, &typed, 256).expect_err("refused");
    assert!(refusal.contains("changed while it was read"), "{refusal}");
    assert_eq!(
        crate::custody::read_held(&first, &typed, 256),
        Ok(OTHER_BOOT.as_bytes().to_vec())
    );
}

fn mapped(dir: &Path, boot: &str) {
    let record = format!("format=4\ninstance=i-0123456789abcdef0\nboot={boot}\nwc.kernel=6.12\n");
    fs::write(dir.join("mappings"), record).expect("written");
}

#[test]
fn a_bind_record_of_this_boot_or_of_no_boot_holds_the_next_run() {
    let scratch = Scratch::new("bound");
    let root = run_dir(&scratch.0, "root");
    let run = run_dir(&root, "killed");
    mapped(&run, OTHER_BOOT);
    assert_eq!(quarantined(&root, BOOT), Ok(()));
    mapped(&run, BOOT);
    let refusal = quarantined(&root, BOOT).expect_err("refused");
    assert!(refusal.contains("release is unproven"), "{refusal}");
    fs::write(run.join("mappings"), b"format=4\n").expect("written");
    assert!(quarantined(&root, BOOT).is_err());
    fs::remove_file(run.join("mappings")).expect("removed");
    assert_eq!(quarantined(&root, BOOT), Ok(()));
    let handoff = run.join("cell-release");
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&handoff)
        .expect("made");
    assert_eq!(quarantined(&root, BOOT), Ok(()));
    mapped(&handoff, BOOT);
    assert!(quarantined(&root, BOOT).is_err_and(|refusal| refusal.contains("cell-release")));
    fs::remove_file(handoff.join("mappings")).expect("removed");
    fs::remove_dir(&handoff).expect("removed");
    fs::write(&handoff, b"").expect("a file at the handoff's name");
    assert!(quarantined(&root, BOOT).is_err());
}

#[test]
fn a_bind_record_parked_at_the_discard_name_holds_the_next_run_as_one_at_the_mappings_name_does() {
    let record = |boot: &str| format!("format=4\ninstance=i-0123456789abcdef0\nboot={boot}\n");
    for handoff in [false, true] {
        let scratch = Scratch::new(if handoff { "parked-handoff" } else { "parked" });
        let root = run_dir(&scratch.0, "root");
        let run = run_dir(&root, "killed");
        if handoff {
            run_dir(&run, "cell-release");
        }
        let parked = run.join("cell-discard");
        assert_eq!(quarantined(&root, BOOT), Ok(()), "no entry");
        fs::write(&parked, record(OTHER_BOOT)).expect("written");
        assert_eq!(quarantined(&root, BOOT), Ok(()), "another boot's record");
        fs::write(&parked, record(BOOT)).expect("written");
        let refusal = quarantined(&root, BOOT).expect_err("this boot's record");
        assert!(refusal.contains("cell-discard holds a bind"), "{refusal}");
        assert!(refusal.contains("release is unproven"), "{refusal}");
        fs::write(&parked, b"format=4\n").expect("written");
        let bootless = quarantined(&root, BOOT).expect_err("a record of no boot");
        let archived = "archive and removal of its run directory";
        assert!(bootless.contains(archived), "{bootless}");
        fs::remove_file(&parked).expect("removed");
        run_dir(&run, "cell-discard");
        assert!(quarantined(&root, BOOT).is_err(), "a directory at the name");
        fs::remove_dir(&parked).expect("removed");
        assert_eq!(quarantined(&root, BOOT), Ok(()), "the entry removed");
    }
}

/// The quarantine treats a bind record as stale only if the record fits within 3,276,766 bytes and its full text contains exactly one `boot=` line identifying another boot.
#[test]
fn a_bind_record_with_two_boot_lines_or_more_bytes_than_a_record_holds_the_next_run() {
    let head = "format=4\ninstance=i-0123456789abcdef0\n";
    let pad = "wc.modules=".to_owned() + &"m".repeat(4096) + "\n";
    let long = (65_535 * 34 + (1 << 20)) + 1 - head.len() - format!("boot={OTHER_BOOT}\n").len();
    let rows = [
        (
            "two lines",
            format!("{head}boot={OTHER_BOOT}\nboot={BOOT}\n"),
            false,
        ),
        (
            "the second past the prefix",
            format!("{head}boot={OTHER_BOOT}\n{pad}boot={BOOT}\n"),
            false,
        ),
        (
            "one line past the prefix",
            format!("{head}{pad}boot={OTHER_BOOT}\n"),
            true,
        ),
        (
            "one byte past the bound",
            format!("{head}boot={OTHER_BOOT}\n{}", "x".repeat(long)),
            false,
        ),
        (
            "the bound",
            format!("{head}boot={OTHER_BOOT}\n{}", "x".repeat(long - 1)),
            true,
        ),
    ];
    for (row, record, passes) in rows {
        for name in ["mappings", "cell-discard", "cell-release/mappings"] {
            let scratch = Scratch::new("boots");
            let root = run_dir(&scratch.0, "root");
            let run = run_dir(&root, "killed");
            run_dir(&run, "cell-release");
            fs::write(run.join(name), &record).expect("written");
            let read = quarantined(&root, BOOT);
            assert_eq!(read.is_ok(), passes, "{row} at {name}: {read:?}");
            if let Err(refusal) = read {
                assert!(
                    refusal.contains("release is unproven"),
                    "{row} at {name}: {refusal}"
                );
            }
        }
    }
}

/// If a current-boot bind record moves between `mappings` and `cell-discard` just before the quarantine reads the source path, the quarantine blocks the next run and reports the destination path.
#[test]
fn a_bind_record_that_moves_between_its_two_names_inside_the_scan_holds_the_next_run() {
    let record = format!("format=4\ninstance=i-0123456789abcdef0\nboot={BOOT}\n");
    for (from, to) in [("cell-discard", "mappings"), ("mappings", "cell-discard")] {
        let scratch = Scratch::new("moved");
        let root = run_dir(&scratch.0, "root");
        let run = run_dir(&root, "killed");
        fs::write(run.join(from), &record).expect("written");
        let mut moves = 0;
        let read = quarantined_by(&root, &mut |path| {
            if path == run.join(from) && moves == 0 {
                fs::rename(run.join(from), run.join(to)).expect("renamed");
                moves += 1;
            }
        });
        assert_eq!(moves, 1, "{from} to {to}");
        let refusal = read.expect_err("a record that stands at one of its names");
        assert!(
            refusal.contains(&format!("{to} holds a bind")),
            "{from} to {to}: {refusal}"
        );
        assert_eq!(fs::read_to_string(run.join(to)).expect("read"), record);
    }
}

#[test]
fn the_run_directory_takes_mode_0700_through_its_descriptor_and_a_swapped_name_is_refused() {
    let scratch = Scratch::new("made");
    let root = run_dir(&scratch.0, "root");
    let state = root.join("run");
    let held = made(&root, &state).expect("made");
    let mode = fs::symlink_metadata(&state)
        .expect("read")
        .permissions()
        .mode()
        & 0o7777;
    assert_eq!(mode, 0o700);
    assert!(made(&root, &state).is_err());
    let other = scratch.0.join("other");
    fs::create_dir(&other).expect("made");
    fs::set_permissions(&other, fs::Permissions::from_mode(0o755)).expect("mode");
    fs::rename(&state, root.join("moved")).expect("moved");
    std::os::unix::fs::symlink(&other, &state).expect("linked");
    let refusal = private_dir(&state, &held).expect_err("the name was swapped");
    assert!(refusal.contains("another entry"), "{refusal}");
    let mode = fs::symlink_metadata(&other)
        .expect("read")
        .permissions()
        .mode()
        & 0o7777;
    assert_eq!(mode, 0o755);
    fs::remove_file(&state).expect("removed");
    fs::create_dir(&state).expect("another directory stands at the name");
    let refusal = private_dir(&state, &held).expect_err("the name names another directory");
    assert!(refusal.contains("another entry"), "{refusal}");
    let linked = scratch.0.join("linked-root");
    std::os::unix::fs::symlink(&root, &linked).expect("linked");
    let refusal = made(&linked, &linked.join("late")).expect_err("a linked root is refused");
    assert!(refusal.contains("another entry"), "{refusal}");
}

const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

fn laid_contract(top: &Path) {
    let bench = top.join(BENCH);
    fs::create_dir_all(&bench).expect("made");
    fs::write(bench.join(WORKLOAD), b"{\"kind\": \"ebs\"}\n").expect("written");
    fs::write(bench.join(SHAPE), b"{}\n").expect("written");
}

#[test]
fn the_commit_is_the_base_commit_the_caller_names_where_it_names_one() {
    let scratch = Scratch::new("named-base");
    laid_contract(&scratch.0);
    let named = Named::of(&scratch.0, Some(OsString::from(COMMIT))).expect("named");
    assert_eq!(named, Named::Base(COMMIT.to_owned()));
    assert_eq!(
        named.record(),
        format!("commit {COMMIT}\nsource base-commit\n")
    );
    assert!(named.said().contains(BASE));
    for refused in [
        "",
        "HEAD",
        &COMMIT[..39],
        &COMMIT.to_uppercase(),
        &format!("{COMMIT}0"),
    ] {
        assert!(
            Named::of(&scratch.0, Some(OsString::from(refused))).is_err(),
            "{refused:?}"
        );
    }
}

fn git(dir: &Path, arguments: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(arguments)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_NAME", "check")
        .env("GIT_AUTHOR_EMAIL", "check@example.invalid")
        .env("GIT_COMMITTER_NAME", "check")
        .env("GIT_COMMITTER_EMAIL", "check@example.invalid")
        .output()
        .expect("git starts");
    assert!(output.status.success(), "git {arguments:?}: {output:?}");
    String::from_utf8(output.stdout)
        .expect("UTF-8")
        .trim()
        .to_owned()
}

#[test]
fn with_no_base_commit_the_commit_is_the_copy_s_tree_and_never_an_enclosing_head() {
    let scratch = Scratch::new("named-tree");
    git(&scratch.0, &["init", "--quiet"]);
    fs::write(
        scratch.0.join("outer"),
        b"the enclosing repository's own file\n",
    )
    .expect("written");
    git(&scratch.0, &["add", "--all"]);
    git(&scratch.0, &["commit", "--quiet", "-m", "outer"]);
    let head = git(&scratch.0, &["rev-parse", "HEAD"]);
    let outer_tree = git(&scratch.0, &["rev-parse", "HEAD^{tree}"]);
    let copy = scratch.0.join("sessions/a");
    laid_contract(&copy);
    fs::create_dir_all(copy.join("target/campaign-perf")).expect("made");
    fs::write(copy.join("target/campaign-perf/measure"), b"built").expect("written");
    let named = Named::of(&copy, None).expect("named");
    let tree = tree_id(&copy).expect("the copy's tree");
    assert_eq!(named, Named::Tree(tree.clone()));
    assert_ne!(named.id(), head);
    assert_ne!(named.id(), outer_tree);
    assert_eq!(named.record(), format!("commit {tree}\nsource tree\n"));
    let alone = Scratch::new("named-alone");
    laid_contract(&alone.0);
    assert_eq!(Named::of(&alone.0, None), Ok(Named::Tree(tree)));
}

#[test]
fn the_run_directory_records_the_commit_and_its_source() {
    let scratch = Scratch::new("recorded");
    let root = run_dir(&scratch.0, "root");
    let state = root.join("run");
    let held = made(&root, &state).expect("made");
    let named = Named::Base(COMMIT.to_owned());
    recorded(&state, &held, &named).expect("recorded");
    let record = state.join(RECORD);
    assert_eq!(fs::read_to_string(&record).expect("read"), named.record());
    let mode = fs::symlink_metadata(&record)
        .expect("read")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600);
    assert!(recorded(&state, &held, &named).is_err());
}

#[test]
fn the_measure_s_environment_names_the_contract_s_shape_record() {
    let top = repository();
    let found = contract(&top, BENCH, Some(OsString::from(COMMIT))).expect("the contract's inputs");
    assert_eq!(found.shape, top.join("campaign-perf/bench/shape.json"));
    assert_eq!(
        found.workload,
        top.join("campaign-perf/bench/workload.json")
    );
    let text = fs::read_to_string(&found.shape).expect("the shape record reads");
    assert!(text.contains("\"buffer_bytes\": 262144"), "{text}");
    let (state, tools) = (PathBuf::from("/s/r"), PathBuf::from("/t/tools"));
    let inputs = Inputs {
        name: "r",
        device: "/dev/nvme1n1",
        volume: "vol0123456789abcdef0",
        manifest: "/m",
        commit: found.named.id(),
        state: &state,
        workload: &found.workload,
        tools: &tools,
        top: &top,
        shape: &found.shape,
        kind: found.kind,
    };
    let options = Options {
        inputs: BENCH.to_owned(),
        bytes: 4096,
        seed: 1,
        limit_s: 60,
        whole: false,
    };
    let table = cell(&inputs, &options).expect("the table is made");
    let command = measure_command(
        Path::new("/measure"),
        found.kind,
        &table,
        &[],
        std::iter::empty(),
        Stdio::null(),
    );
    let shape = command
        .get_envs()
        .find(|(name, _)| *name == "KESTRIKE_CELL_SHAPE")
        .and_then(|(_, value)| value);
    assert_eq!(shape, Some(found.shape.as_os_str()));
    let commit = command
        .get_envs()
        .find(|(name, _)| *name == "KESTRIKE_CELL_COMMIT")
        .and_then(|(_, value)| value);
    assert_eq!(commit, Some(std::ffi::OsStr::new(COMMIT)));
}

const STAND_IN: &str = r#"#!/bin/sh
state="$KESTRIKE_CELL_STATE"
plan="$KESTRIKE_CELL_TOP/plan"
printf '%s\n' "$@" > "$state/arguments"
env | grep -E '^KESTRIKE_(CELL_|ALLOW_NO_IOMMU=)' | LC_ALL=C sort > "$state/environment"
readlink "/proc/$$/fd/0" > "$state/input"
digest() { sha256sum < "$1" | cut -d ' ' -f 1; }
if [ -e "$plan/samples" ]; then
  {
    printf '{"form":1,"kind":"%s","seed":%s,"workload_sha256":"%s","run":"%s"}\n' \
      "${KESTRIKE_CELL_KIND-ebs}" "$KESTRIKE_CELL_SEED" "$(digest "$KESTRIKE_CELL_WORKLOAD")" "$KESTRIKE_CELL_RUN"
    tail -n +2 "$plan/samples"
  } > "$state/cell-samples"
  printf '{"form":1,"exit":%s,"compare":"%s","clock":"%s","run":"%s","kind":"%s","seed":%s,"workload_sha256":"%s","shape":{"sha256":"%s"},"executable_sha256":"%s","samples_sha256":"%s"}\n' \
    "$(cat "$plan/exit")" "$(cat "$plan/compare" 2> /dev/null || echo "$KESTRIKE_CELL_COMPARE")" "$KESTRIKE_CELL_CLOCK" \
    "$(cat "$plan/run" 2> /dev/null || echo "$KESTRIKE_CELL_RUN")" "${KESTRIKE_CELL_KIND-ebs}" "$KESTRIKE_CELL_SEED" \
    "$(digest "$KESTRIKE_CELL_WORKLOAD")" "$(digest "$(cat "$plan/shape" 2> /dev/null || echo "$KESTRIKE_CELL_SHAPE")")" \
    "$(cat "$plan/executable" 2> /dev/null || digest "$0")" "$(digest "$state/cell-samples")" > "$state/cell-record"
  if [ -e "$plan/unsampled" ]; then rm "$state/cell-samples"; fi
fi
if [ -e "$plan/hold" ]; then
  n=0; while [ ! -e "$plan/go" ] && [ "$n" -lt 600 ]; do sleep 0.1; n=$((n + 1)); done
fi
if [ -e "$plan/linger" ]; then
  exec 3<&0
  ( n=0; while [ ! -e "$plan/release" ] && [ "$n" -lt 600 ]; do sleep 0.1; n=$((n + 1)); done ) > /dev/null 2>&1 &
fi
if [ -e "$plan/signal" ]; then kill -s "$(cat "$plan/signal")" $$; fi
exit "$(cat "$plan/status" 2> /dev/null || cat "$plan/exit")"
"#;

const ROOT: &str = "CAMPAIGN_PERF_STATE_ROOT";

fn options() -> Options {
    Options {
        inputs: BENCH.to_owned(),
        bytes: 8192,
        seed: 3,
        limit_s: 60,
        whole: false,
    }
}

struct Cell {
    scratch: Scratch,
    top: PathBuf,
    root: PathBuf,
    host: Host,
}

impl Cell {
    fn new(case: &str) -> Self {
        let scratch = Scratch::private(case);
        let top = scratch.0.join("top");
        laid_contract(&top);
        let out = top.join("target/campaign-perf");
        fs::create_dir_all(&out).expect("made");
        script(&out.join("measure"), STAND_IN);
        fs::write(out.join("kestrike-tools"), b"tools").expect("written");
        fs::create_dir(top.join("plan")).expect("made");
        let root = run_dir(&scratch.0, "root");
        let sys = sys_with(&scratch, "vol0123456789abcdef0");
        let vars = std::env::vars_os()
            .filter(|(name, _)| {
                let name = name.to_string_lossy();
                !name.starts_with("CAMPAIGN_PERF_") && name != "KESTRIKE_ALLOW_NO_IOMMU"
            })
            .collect();
        let host = Host {
            vars,
            sys,
            boot: BOOT.to_owned(),
            room: 1,
        };
        let mut cell = Self {
            scratch,
            top,
            root,
            host,
        };
        for (name, value) in [
            (
                "CAMPAIGN_PERF_VOLUME_OF_ANOTHER_CELL",
                "vol0fedcba9876543210",
            ),
            ("CAMPAIGN_PERF_DEVICE", "/dev/nvme1n1"),
            ("CAMPAIGN_PERF_VOLUME", "vol0123456789abcdef0"),
            ("CAMPAIGN_PERF_WC_MANIFEST", "/m/wc.json"),
            ("KESTRIKE_ALLOW_NO_IOMMU", "1"),
            (BASE, COMMIT),
        ] {
            cell.set(name, Some(value));
        }
        let root = cell.root.to_str().expect("UTF-8").to_owned();
        cell.set(ROOT, Some(&root));
        cell
    }

    fn set(&mut self, name: &str, value: Option<&str>) {
        self.host.vars.retain(|(known, _)| known != name);
        if let Some(value) = value {
            self.host.vars.push((name.into(), value.into()));
        }
    }

    fn plan(&self, exit: u8, samples: Option<&str>) {
        let plan = self.top.join("plan");
        fs::write(plan.join("exit"), exit.to_string()).expect("written");
        match samples {
            Some(samples) => fs::write(plan.join("samples"), samples).expect("written"),
            None => drop(fs::remove_file(plan.join("samples"))),
        }
    }

    fn run(&self) -> Result<Saturation, String> {
        verified(&self.top, &options(), &self.host, &mut std::io::sink())
    }

    fn status(&self, out: &mut impl std::io::Write, err: &mut impl std::io::Write) -> u8 {
        status(&self.top, &options(), &self.host, out, err)
    }

    fn first_line(&self, state: &Path) -> String {
        let name = state.file_name().and_then(|name| name.to_str());
        format!(
            "verify: run {}: KESTRIKE_CELL_COMMIT {COMMIT} is the base commit {BASE} names\n",
            name.expect("UTF-8")
        )
    }

    fn runs(&self) -> Vec<PathBuf> {
        let entries = fs::read_dir(&self.root).expect("the state root lists");
        let mut runs: Vec<PathBuf> = entries
            .map(|entry| entry.expect("an entry").path())
            .filter(|path| {
                path.file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with("check-"))
            })
            .collect();
        runs.sort();
        runs
    }
}

fn text(path: PathBuf) -> String {
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// Writes to the returned pipe fail with `ErrorKind::BrokenPipe`.
fn closed() -> std::io::PipeWriter {
    let (reader, writer) = std::io::pipe().expect("a pipe");
    drop(reader);
    writer
}

fn shown(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).expect("UTF-8")
}

#[test]
fn verify_writes_its_two_lines_and_exits_0_and_an_unknown_outcome_exits_128_with_its_reason() {
    let cell = Cell::new("lines");
    cell.plan(0, Some(CLEAN));
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(cell.status(&mut out, &mut err), 0);
    let runs = cell.runs();
    let [state] = runs.as_slice() else {
        panic!("the state root holds {runs:?}, not one run directory");
    };
    let first = cell.first_line(state);
    let last = first.replace(
        &format!("KESTRIKE_CELL_COMMIT {COMMIT} is the base commit {BASE} names"),
        "the saturation's 1 get rows hold 1 hits and no error row",
    );
    assert_eq!(shown(out), format!("{first}{last}"));
    assert_eq!(shown(err), "");
    fs::remove_dir_all(state).expect("removed");
    cell.plan(0, None);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(cell.status(&mut out, &mut err), 128);
    let runs = cell.runs();
    let [state] = runs.as_slice() else {
        panic!("the state root holds {runs:?}, not one run directory");
    };
    assert_eq!(shown(out), cell.first_line(state));
    let reason = shown(err);
    assert!(
        reason.starts_with("check verify: the measure run "),
        "{reason}"
    );
    assert!(
        reason.ends_with("No such file or directory (os error 2)\n"),
        "{reason}"
    );
}

#[test]
fn a_standard_output_whose_reader_has_ended_exits_128_before_any_measure_and_never_101() {
    let cell = Cell::new("closed-output");
    cell.plan(0, Some(CLEAN));
    let mut err = Vec::new();
    assert_eq!(cell.status(&mut closed(), &mut err), 128);
    let reason = shown(err);
    let wanted = "check verify: standard output cannot be written: Broken pipe (os error 32)\n";
    assert_eq!(reason, wanted);
    let mut buffered = BufWriter::new(closed());
    assert_eq!(cell.status(&mut buffered, &mut closed()), 128);
    let runs = cell.runs();
    assert_eq!(runs.len(), 2, "{runs:?}");
    for state in runs {
        assert!(state.join(RECORD).is_file(), "{}", state.display());
        let started = state.join("arguments");
        assert!(
            !started.exists(),
            "a measure started: {}",
            started.display()
        );
    }
}

#[test]
fn a_reader_that_ends_behind_the_first_line_leaves_a_verified_run_at_128_and_never_101() {
    let cell = Cell::new("closed-behind");
    cell.plan(0, Some(CLEAN));
    fs::write(cell.top.join("plan/hold"), b"").expect("written");
    let (reader, mut writer) = std::io::pipe().expect("a pipe");
    let go = cell.top.join("plan/go");
    let read = std::thread::spawn(move || {
        let mut line = String::new();
        let read = BufReader::new(reader).read_line(&mut line);
        fs::write(go, b"").expect("written");
        read.map(|_| line)
    });
    let mut err = Vec::new();
    let status = cell.status(&mut writer, &mut err);
    drop(writer);
    let first = read.join().expect("the reader's thread ends");
    assert_eq!(status, 128);
    let runs = cell.runs();
    let [state] = runs.as_slice() else {
        panic!("the state root holds {runs:?}, not one run directory");
    };
    assert_eq!(first.expect("the first line reads"), cell.first_line(state));
    assert!(state.join("arguments").is_file(), "the measure ran");
    let rows = |samples: &str| samples.split_once('\n').map(|(_, rows)| rows.to_owned());
    let stand = rows(&text(state.join("cell-samples")));
    assert_eq!(stand, rows(CLEAN), "the rows behind the launch's header");
    let reason = shown(err);
    let wanted = "check verify: standard output cannot be written: Broken pipe (os error 32)\n";
    assert_eq!(reason, wanted);
}

#[test]
fn a_measure_that_a_signal_ends_or_that_exits_2_or_over_its_record_of_exit_0_leaves_verify_at_128_and_never_101()
 {
    for (plan, word, sampled, end) in [
        ("signal", "KILL", true, "ended with signal: 9 (SIGKILL)"),
        ("status", "2", false, "exited 2, its refusal ahead of a run"),
        (
            "status",
            "1",
            true,
            "exited exit status: 1 over its record of exit 0",
        ),
    ] {
        let cell = Cell::new("unknown-end");
        cell.plan(0, sampled.then_some(CLEAN));
        fs::write(cell.top.join("plan").join(plan), word).expect("written");
        let (mut out, mut err) = (Vec::new(), Vec::new());
        assert_eq!(cell.status(&mut out, &mut err), 128, "{end}");
        let runs = cell.runs();
        let [state] = runs.as_slice() else {
            panic!("the state root holds {runs:?}, not one run directory");
        };
        assert_eq!(shown(out), cell.first_line(state), "{end}");
        assert_eq!(state.join(CELL_RECORD).is_file(), sampled, "{end}");
        let reason = shown(err);
        assert!(
            reason.starts_with("check verify: the measure run check-"),
            "{reason}"
        );
        let wanted = format!("{end}, and its outcome is unknown");
        assert!(reason.contains(&wanted), "{reason}");
    }
}

#[test]
fn a_verified_run_hands_the_measure_the_caller_s_cell_and_holds_the_lock_until_the_measure_ends() {
    let inherited = "KESTRIKE_CELL_TARGETS";
    if std::env::var_os(inherited).is_none() {
        let again = Command::new(std::env::current_exe().expect("the test executable"))
            .args([
                "measuring_tests::a_verified_run_hands_the_measure_the_caller_s_cell_and_holds_the_lock_until_the_measure_ends",
                "--exact",
                "--test-threads=1",
            ])
            .env(inherited, "/an/inherited/targets/file")
            .output()
            .expect("the child starts");
        assert!(again.status.success(), "{again:?}");
        let said = String::from_utf8_lossy(&again.stdout);
        assert!(said.contains("test result: ok. 1 passed"), "{said}");
        return;
    }
    let cell = Cell::new("verified");
    run_dir(&cell.root, "earlier");
    cell.plan(0, Some(CLEAN));
    fs::write(cell.top.join("plan/linger"), b"").expect("written");
    let counted = cell.run().expect("the run is verified");
    assert_eq!((counted.gets, counted.hits, counted.errors), (1, 1, 0));
    let gate = cell.root.join(GATE);
    let held = Lock::take(&gate, Duration::ZERO).err();
    let held = held.expect("a process of the measure holds the lock behind verify's return");
    assert!(held.contains("another holder held"), "{held}");
    fs::write(cell.top.join("plan/release"), b"").expect("written");
    Lock::take(&gate, Duration::from_secs(60)).expect("the lock is free once the measure ends");
    let runs = cell.runs();
    let [state] = runs.as_slice() else {
        panic!("the state root holds {runs:?}, not one run directory");
    };
    let name = state
        .file_name()
        .and_then(|name| name.to_str())
        .expect("UTF-8");
    let mode = fs::symlink_metadata(state)
        .expect("read")
        .permissions()
        .mode()
        & 0o7777;
    assert_eq!(mode, 0o700);
    let record = format!("commit {COMMIT}\nsource base-commit\n");
    assert_eq!(text(state.join(RECORD)), record);
    assert_eq!(text(state.join("input")), format!("{}\n", gate.display()));
    assert_eq!(text(state.join("arguments")), "measure\n");
    let shown = |path: PathBuf| path.to_str().expect("UTF-8").to_owned();
    let wanted = [
        ("ADMITTED_SERIAL", "vol0123456789abcdef0".to_owned()),
        ("BYTES", "8192".to_owned()),
        ("CLASS", "characterization".to_owned()),
        ("CLOCK", "scripted".to_owned()),
        ("COMMIT", COMMIT.to_owned()),
        ("COMPARE", "whole".to_owned()),
        ("CYCLE", "1".to_owned()),
        ("DEVICE", "/dev/nvme1n1".to_owned()),
        ("LIMIT_S", "60".to_owned()),
        ("RUN", name.to_owned()),
        ("SEED", "3".to_owned()),
        ("SHAPE", shown(cell.top.join(BENCH).join(SHAPE))),
        ("STATE", shown(state.clone())),
        (
            "TOOLS",
            shown(cell.top.join("target/campaign-perf/kestrike-tools")),
        ),
        ("TOP", shown(cell.top.clone())),
        ("WC_MANIFEST", "/m/wc.json".to_owned()),
        ("WORKLOAD", shown(cell.top.join(BENCH).join(WORKLOAD))),
    ];
    let mut environment = "KESTRIKE_ALLOW_NO_IOMMU=1\n".to_owned();
    for (name, value) in wanted {
        environment.push_str(&format!("KESTRIKE_CELL_{name}={value}\n"));
    }
    assert_eq!(text(state.join("environment")), environment);
}

const EBS_RUN: &str = r#"measure
KESTRIKE_ALLOW_NO_IOMMU=1
KESTRIKE_CELL_ADMITTED_SERIAL=vol0123456789abcdef0
KESTRIKE_CELL_BYTES=8192
KESTRIKE_CELL_CLASS=characterization
KESTRIKE_CELL_CLOCK=scripted
KESTRIKE_CELL_COMMIT=0123456789abcdef0123456789abcdef01234567
KESTRIKE_CELL_COMPARE=whole
KESTRIKE_CELL_CYCLE=1
KESTRIKE_CELL_DEVICE=/dev/nvme1n1
KESTRIKE_CELL_LIMIT_S=60
KESTRIKE_CELL_RUN=<run>
KESTRIKE_CELL_SEED=3
KESTRIKE_CELL_SHAPE=<top>/campaign-perf/bench/shape.json
KESTRIKE_CELL_STATE=<root>/<run>
KESTRIKE_CELL_TOOLS=<top>/target/campaign-perf/kestrike-tools
KESTRIKE_CELL_TOP=<top>
KESTRIKE_CELL_WC_MANIFEST=/m/wc.json
KESTRIKE_CELL_WORKLOAD=<top>/campaign-perf/bench/workload.json
commit 0123456789abcdef0123456789abcdef01234567
source base-commit
{"form":1,"exit":0,"compare":"whole","clock":"scripted","run":"<run>","kind":"ebs","seed":3,"workload_sha256":"<workload>","shape":{"sha256":"<shape>"},"executable_sha256":"<measure>","samples_sha256":"<samples>"}
verify: run <run>: KESTRIKE_CELL_COMMIT 0123456789abcdef0123456789abcdef01234567 is the base commit CAMPAIGN_PERF_BASE_COMMIT names
verify: run <run>: the saturation's 1 get rows hold 1 hits and no error row
"#;

const NVME_RUN: &str = r#"kinds-measure
KESTRIKE_ALLOW_NO_IOMMU=1
KESTRIKE_CELL_ADMITTED_SERIAL=vol0123456789abcdef0
KESTRIKE_CELL_BYTES=8192
KESTRIKE_CELL_CLASS=characterization
KESTRIKE_CELL_CLOCK=scripted
KESTRIKE_CELL_COMMIT=0123456789abcdef0123456789abcdef01234567
KESTRIKE_CELL_COMPARE=edges
KESTRIKE_CELL_CYCLE=1
KESTRIKE_CELL_DEVICE=/dev/nvme1n1
KESTRIKE_CELL_KIND=nvme
KESTRIKE_CELL_LIMIT_S=60
KESTRIKE_CELL_RUN=<run>
KESTRIKE_CELL_SEED=3
KESTRIKE_CELL_SERIAL=vol0123456789abcdef0
KESTRIKE_CELL_SHAPE=<top>/campaign-perf/nvme/bench/shape.json
KESTRIKE_CELL_STATE=<root>/<run>
KESTRIKE_CELL_TOOLS=<top>/target/campaign-perf/kestrike-tools
KESTRIKE_CELL_TOP=<top>
KESTRIKE_CELL_VOLUME=vol-0
KESTRIKE_CELL_WC_MANIFEST=/m/wc.json
KESTRIKE_CELL_WORKLOAD=<top>/campaign-perf/nvme/bench/workload.json
commit 0123456789abcdef0123456789abcdef01234567
source base-commit
{"form":1,"exit":0,"compare":"edges","clock":"scripted","run":"<run>","kind":"nvme","seed":3,"workload_sha256":"<workload>","shape":{"sha256":"<shape>"},"executable_sha256":"<measure>","samples_sha256":"<samples>"}
verify: run <run>: KESTRIKE_CELL_COMMIT 0123456789abcdef0123456789abcdef01234567 is the base commit CAMPAIGN_PERF_BASE_COMMIT names
verify: run <run>: the saturation's 1 get rows hold 1 hits and no error row
"#;

const HDD_RUN: &str = r#"kinds-measure
KESTRIKE_ALLOW_NO_IOMMU=1
KESTRIKE_CELL_ADMITTED_SERIAL=vol0123456789abcdef0
KESTRIKE_CELL_BYTES=8192
KESTRIKE_CELL_CLASS=characterization
KESTRIKE_CELL_CLOCK=scripted
KESTRIKE_CELL_COMMIT=0123456789abcdef0123456789abcdef01234567
KESTRIKE_CELL_COMPARE=whole
KESTRIKE_CELL_CYCLE=1
KESTRIKE_CELL_DEVICE=/dev/nvme1n1
KESTRIKE_CELL_KIND=hdd
KESTRIKE_CELL_LIMIT_S=60
KESTRIKE_CELL_RUN=<run>
KESTRIKE_CELL_SEED=3
KESTRIKE_CELL_SHAPE=<top>/campaign-perf/bench/shape.json
KESTRIKE_CELL_STATE=<root>/<run>
KESTRIKE_CELL_TOOLS=<top>/target/campaign-perf/kestrike-tools
KESTRIKE_CELL_TOP=<top>
KESTRIKE_CELL_VOLUME=vol0123456789abcdef0
KESTRIKE_CELL_WC_MANIFEST=/m/wc.json
KESTRIKE_CELL_WORKLOAD=<top>/campaign-perf/bench/workload.json
commit 0123456789abcdef0123456789abcdef01234567
source base-commit
{"form":1,"exit":0,"compare":"whole","clock":"scripted","run":"<run>","kind":"hdd","seed":3,"workload_sha256":"<workload>","shape":{"sha256":"<shape>"},"executable_sha256":"<measure>","samples_sha256":"<samples>"}
verify: run <run>: KESTRIKE_CELL_COMMIT 0123456789abcdef0123456789abcdef01234567 is the base commit CAMPAIGN_PERF_BASE_COMMIT names
verify: run <run>: the saturation's 1 get rows hold 1 hits and no error row
"#;

const WHOLE: [&str; 2] = ["--compare", "whole"];

const VOLUME: &str = "vol0123456789abcdef0";

#[test]
fn a_run_of_kind_hdd_names_an_st1_volume_by_its_id_and_a_directly_attached_disk_by_its_serial() {
    for added in [&[][..], &WHOLE] {
        assert_eq!(words_of(&laid_run("hdd", BENCH, VOLUME, added)), HDD_RUN);
    }
    let short = "vol0123aBcD";
    let pairs = [
        (
            "_ADMITTED_SERIAL=vol0123456789abcdef0\n",
            "_ADMITTED_SERIAL=vol0123aBcD\n",
        ),
        ("_VOLUME=vol0123456789abcdef0\n", "_VOLUME=vol0123aBcD\n"),
    ];
    let found = words_of(&laid_run("hdd", BENCH, short, &[]));
    assert_eq!(found, changed(HDD_RUN, &pairs));
    let direct = |serial: &str| {
        let admitted = format!("_ADMITTED_SERIAL={serial}\n");
        let stated = format!("_SEED=3\nKESTRIKE_CELL_SERIAL={serial}\n");
        let pairs = [
            ("_ADMITTED_SERIAL=vol0123456789abcdef0\n", &*admitted),
            ("_SEED=3\n", &stated),
            ("_VOLUME=vol0123456789abcdef0\n", "_VOLUME=vol-0\n"),
        ];
        changed(HDD_RUN, &pairs)
    };
    for serial in ["AWS1F2E3D4C5B6A7980", "vol", "vol0123456789abcdeg0"] {
        let found = words_of(&laid_run("hdd", BENCH, serial, &[]));
        assert_eq!(found, direct(serial));
    }
}

#[test]
fn a_run_of_kind_hdd_with_no_serial_and_no_volume_id_is_refused_by_the_variable_s_name() {
    for (stated, fault) in [
        (None, "CAMPAIGN_PERF_VOLUME is unset"),
        (Some(""), "which CAMPAIGN_PERF_VOLUME names otherwise"),
    ] {
        let (mut cell, options) = laid_run("hdd", BENCH, "", &[]);
        cell.set("CAMPAIGN_PERF_VOLUME", stated);
        let ran = verified(&cell.top, &options, &cell.host, &mut std::io::sink());
        let refusal = ran.expect_err("a run on no named device");
        assert!(refusal.contains(fault), "{refusal}");
        assert!(cell.runs().is_empty(), "{stated:?}: a run started");
    }
}

#[test]
fn a_run_of_kind_ebs_and_one_of_kind_nvme_hold_each_word_of_their_command_and_records() {
    for added in [&[][..], &WHOLE] {
        assert_eq!(words_of(&laid_run("ebs", BENCH, VOLUME, added)), EBS_RUN);
    }
    let disk = |added: &[&str]| words_of(&laid_run("nvme", DISK_BENCH, VOLUME, added));
    assert_eq!(disk(&[]), NVME_RUN);
    let whole = changed(
        NVME_RUN,
        &[
            ("_COMPARE=edges\n", "_COMPARE=whole\n"),
            ("\"compare\":\"edges\"", "\"compare\":\"whole\""),
        ],
    );
    assert_eq!(disk(&WHOLE), whole);
}

fn changed(words: &str, pairs: &[(&str, &str)]) -> String {
    pairs.iter().fold(words.to_owned(), |words, (from, to)| {
        assert_eq!(words.matches(from).count(), 1, "{from}");
        words.replace(from, to)
    })
}

fn laid_run(kind: &str, inputs: &str, serial: &str, added: &[&str]) -> (Cell, Options) {
    let mut cell = Cell::new("kinds");
    let bench = cell.top.join(inputs);
    fs::create_dir_all(&bench).expect("made");
    let workload = format!("{{\"kind\": \"{kind}\"}}\n");
    fs::write(bench.join(WORKLOAD), workload).expect("written");
    fs::write(bench.join(SHAPE), b"{}\n").expect("written");
    sys_with(&cell.scratch, serial);
    cell.set("CAMPAIGN_PERF_VOLUME", Some(serial));
    cell.plan(0, Some(CLEAN));
    let words = format!("--inputs {inputs} --bytes 8192 --seed 3 --limit-s 60");
    let words = words.split(' ').chain(added.iter().copied());
    let words: Vec<String> = words.map(str::to_owned).collect();
    let options = Options::parse(&words).expect("the options read");
    (cell, options)
}

fn words_of((cell, options): &(Cell, Options)) -> String {
    let mut out = Vec::new();
    let ran = verified(&cell.top, options, &cell.host, &mut out);
    ran.expect("the run is verified");
    let runs = cell.runs();
    let [state] = runs.as_slice() else {
        panic!("the state root holds {runs:?}, not one run directory");
    };
    let kept = ["arguments", "environment", RECORD, CELL_RECORD];
    let kept = kept.map(|name| text(state.join(name))).concat();
    let place = |path: &Path| path.to_str().expect("UTF-8").to_owned();
    let digest = |path: PathBuf| crate::sha256::hex(text(path).as_bytes());
    let bench = cell.top.join(&options.inputs);
    let named = [
        (digest(bench.join(WORKLOAD)), "<workload>"),
        (digest(bench.join(SHAPE)), "<shape>"),
        (crate::sha256::hex(STAND_IN.as_bytes()), "<measure>"),
        (digest(state.join("cell-samples")), "<samples>"),
        (place(&cell.top), "<top>"),
        (place(&cell.root), "<root>"),
        (
            place(Path::new(state.file_name().expect("a name"))),
            "<run>",
        ),
    ];
    let words = kept + &shown(out);
    (named.iter()).fold(words, |words, (held, name)| words.replace(held, name))
}

#[test]
fn a_run_of_a_local_disk_whose_record_states_another_compare_than_its_launch_is_unknown() {
    for (added, stated, launched) in [(&WHOLE[..], "edges", "whole"), (&[], "whole", "edges")] {
        let (cell, options) = laid_run("nvme", DISK_BENCH, VOLUME, added);
        fs::write(cell.top.join("plan").join("compare"), stated).expect("written");
        let ran = verified(&cell.top, &options, &cell.host, &mut std::io::sink());
        let refusal = ran.expect_err("another compare is refused");
        assert!(refusal.contains("its outcome is unknown"), "{refusal}");
        let fault = format!("the record is of another compare than {launched}");
        assert!(refusal.ends_with(&fault), "{refusal}");
    }
}

#[test]
fn with_no_base_commit_the_run_s_record_and_the_measure_name_the_copy_s_tree() {
    let mut cell = Cell::new("tree-run");
    cell.set(BASE, None);
    cell.plan(0, Some(CLEAN));
    let tree = tree_id(&cell.top).expect("the copy's tree");
    cell.run().expect("the run is verified");
    let runs = cell.runs();
    let [state] = runs.as_slice() else {
        panic!("the state root holds {runs:?}, not one run directory");
    };
    let record = format!("commit {tree}\nsource tree\n");
    assert_eq!(text(state.join(RECORD)), record);
    let commit = format!("KESTRIKE_CELL_COMMIT={tree}\n");
    assert!(text(state.join("environment")).contains(&commit));
}

#[test]
fn a_run_whose_record_states_another_run_or_shape_is_unknown() {
    for (name, text, fault) in [
        ("run", "check-1-2-3\n", "the record is of another run"),
        ("shape", "/dev/null\n", "the record is of another shape"),
        ("executable", "ab\n", "the record is of another executable"),
    ] {
        let cell = Cell::new("other-record");
        cell.plan(0, Some(CLEAN));
        fs::write(cell.top.join("plan").join(name), text).expect("written");
        let refusal = cell.run().expect_err("another record is refused");
        assert!(refusal.contains("its outcome is unknown"), "{refusal}");
        assert!(refusal.contains(fault), "{refusal}");
    }
}

#[test]
fn a_run_whose_samples_are_absent_or_cut_is_unknown() {
    let cell = Cell::new("unknown");
    cell.plan(0, None);
    let reason = cell.run().expect_err("no samples file stands");
    assert!(reason.contains("its outcome is unknown"), "{reason}");
    let restart = CLEAN
        .find("{\"phase\":\"restart\"")
        .expect("the restart opens");
    cell.plan(0, Some(&CLEAN[..restart]));
    let reason = cell
        .run()
        .expect_err("the samples end behind the saturation");
    assert!(reason.contains("ends after 3 of its 5 phases"), "{reason}");
    assert_eq!(cell.runs().len(), 2);
}

#[test]
fn a_run_whose_record_is_right_and_whose_samples_file_is_gone_exits_128_and_names_the_file() {
    let cell = Cell::new("unsampled");
    cell.plan(0, Some(CLEAN));
    fs::write(cell.top.join("plan").join("unsampled"), b"").expect("written");
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(cell.status(&mut out, &mut err), 128);
    let runs = cell.runs();
    let [state] = runs.as_slice() else {
        panic!("the state root holds {runs:?}, not one run directory");
    };
    let samples = state.join("cell-samples");
    assert!(state.join(CELL_RECORD).is_file() && !samples.exists());
    let reason = shown(err);
    assert!(reason.contains("its outcome is unknown"), "{reason}");
    let named = format!(
        "{}: it cannot be read: No such file or directory (os error 2)\n",
        samples.display()
    );
    assert!(reason.ends_with(&named), "{reason}");
}

#[test]
#[should_panic(expected = "get rows read error")]
fn a_run_with_a_saturation_error_row_fails_verify_by_an_assertion() {
    let cell = Cell::new("refused-row");
    cell.plan(0, Some(&CLEAN.replace("8192,\"hit\"", "8192,\"error\"")));
    let _ = cell.run();
}

#[test]
fn a_run_with_a_refused_or_missed_get_in_the_saturation_fails_verify_by_an_assertion_and_one_in_the_steady_phase_or_the_restart_passes()
 {
    let cell = Cell::new("refused-get");
    let steady = ("{\"phase\":\"steady\",\"begin_us\":3}\n", "3,3,4");
    let hit = ("[5,5,6,\"get\",1,8192,\"hit\"]\n", "6,6,7");
    let restart = ("{\"phase\":\"restart\",\"begin_us\":8}\n", "8,8,9");
    let laid = |(behind, times): (&str, &str), outcomes: &[&str]| {
        assert_eq!(CLEAN.matches(behind).count(), 1, "{behind}");
        let row = |outcome: &&str| format!("[{times},\"get\",2,8192,\"{outcome}\"]\n");
        let rows: String = outcomes.iter().map(row).collect();
        CLEAN.replace(behind, &format!("{behind}{rows}"))
    };
    for outcomes in [&["refused"][..], &["miss"], &["refused", "miss"]] {
        cell.plan(0, Some(&laid(hit, outcomes)));
        let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| cell.run()));
        let refusal = ended.expect_err("verify fails by an assertion");
        let said = refusal.downcast_ref::<String>().expect("a message");
        let (run, what) = said
            .split_once(": ")
            .expect("the run's name and the refusal");
        assert!(run.starts_with("the measure run check-"), "{said}");
        let (count, gets) = (outcomes.len(), outcomes.len() + 1);
        let wanted = format!("{count} of the saturation's {gets} get rows read refused or miss");
        assert_eq!(what, wanted);
    }
    for phase in [steady, restart] {
        cell.plan(0, Some(&laid(phase, &["refused", "miss"])));
        let counted = cell.run().expect("the units read no figure of the phase");
        assert_eq!((counted.gets, counted.hits), (1, 1));
    }
}

#[test]
fn a_run_with_a_mismatched_get_in_the_steady_phase_the_saturation_or_the_restart_fails_verify_by_an_assertion_with_the_count_and_the_first_line()
 {
    let cell = Cell::new("refused-bytes");
    let steady = "{\"phase\":\"steady\",\"begin_us\":3}\n";
    let hit = "[5,5,6,\"get\",1,8192,\"hit\"]\n";
    let restart = "{\"phase\":\"restart\",\"begin_us\":8}\n";
    let in_steady = (steady, "[3,3,4,\"get\",2,8192,\"mismatched\"]\n");
    let in_saturation = (hit, "[6,6,7,\"get\",2,8192,\"mismatched\"]\n");
    let in_restart = (restart, "[8,8,9,\"get\",2,8192,\"mismatched\"]\n");
    for (rows, count, line) in [
        (&[in_steady][..], 1, 5),
        (&[in_saturation], 1, 8),
        (&[in_restart], 1, 10),
        (&[in_steady, in_restart], 2, 5),
    ] {
        let mut samples = CLEAN.to_owned();
        for (behind, row) in rows {
            assert_eq!(CLEAN.matches(behind).count(), 1, "{behind}");
            samples = samples.replace(behind, &format!("{behind}{row}"));
        }
        cell.plan(0, Some(&samples));
        let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| cell.run()));
        let refusal = ended.expect_err("verify fails by an assertion");
        let said = refusal.downcast_ref::<String>().expect("a message");
        let (run, what) = said
            .split_once(": ")
            .expect("the run's name and the refusal");
        assert!(run.starts_with("the measure run check-"), "{said}");
        let wanted = format!(
            "{count} get rows read mismatched, the first at line {line} of its samples file"
        );
        assert_eq!(what, wanted);
    }
}

#[test]
#[should_panic(expected = "exited exit status: 1")]
fn a_measure_that_exits_1_over_clean_samples_fails_verify_by_an_assertion() {
    let cell = Cell::new("refused-exit");
    cell.plan(1, Some(CLEAN));
    let _ = cell.run();
}

#[test]
fn a_measure_that_exits_3_over_clean_samples_leaves_verify_at_128_and_passes_no_run() {
    let cell = Cell::new("unnamed-exit");
    cell.plan(3, Some(CLEAN));
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(cell.status(&mut out, &mut err), 128);
    let reason = shown(err);
    let wanted = "exited exit status: 3, a status that the measure names for no end, and its outcome is unknown";
    assert!(reason.contains(wanted), "{reason}");
    assert_eq!(shown(out).lines().count(), 1, "the first line alone");
}

fn refused(cell: &Cell, wanted: &str) {
    let reason = cell.run().expect_err(wanted);
    assert!(reason.contains(wanted), "{wanted}: {reason}");
    let runs = cell.runs();
    assert!(runs.is_empty(), "{wanted}: a run started in {runs:?}");
}

#[test]
fn verify_starts_no_measure_behind_a_refused_root_device_input_or_executable() {
    let mut cell = Cell::new("refusals");
    cell.plan(0, Some(CLEAN));
    let root = cell.root.to_str().expect("UTF-8").to_owned();
    cell.set(ROOT, Some("/run/check-absent-root"));
    refused(&cell, "stands at or under /run");
    cell.set(ROOT, Some(&root));
    fs::set_permissions(&cell.root, fs::Permissions::from_mode(0o770)).expect("mode");
    refused(
        &cell,
        "is no directory that root or this user alone may change",
    );
    fs::set_permissions(&cell.root, fs::Permissions::from_mode(0o700)).expect("mode");
    cell.set("CAMPAIGN_PERF_VOLUME", Some("vol0fedcba9876543210"));
    refused(&cell, "names otherwise");
    cell.set("CAMPAIGN_PERF_VOLUME", None);
    refused(&cell, "CAMPAIGN_PERF_VOLUME is unset");
    cell.set("CAMPAIGN_PERF_VOLUME", Some("vol0123456789abcdef0"));
    cell.set("CAMPAIGN_PERF_DEVICE", Some("/dev/nvme1.n1"));
    refused(&cell, "is no /dev/<letters and digits>");
    cell.set("CAMPAIGN_PERF_DEVICE", Some("/dev/nvme1n1"));
    cell.set(BASE, Some("HEAD"));
    refused(&cell, "is no commit id");
    cell.set(BASE, Some(COMMIT));
    cell.host.room = u64::MAX;
    refused(&cell, "archive and remove");
    cell.host.room = 1;
    let measure = cell.top.join("target/campaign-perf/measure");
    let kept = cell.scratch.0.join("kept");
    fs::rename(&measure, &kept).expect("moved");
    std::os::unix::fs::symlink(&kept, &measure).expect("linked");
    refused(&cell, "measure is no regular file");
    fs::remove_file(&measure).expect("removed");
    fs::rename(&kept, &measure).expect("moved back");
    marked(&cell.root, "killed", BOOT.as_bytes());
    refused(&cell, "reboot the host before the next bind");
    fs::remove_file(cell.root.join("killed").join(UNSTOPPED)).expect("removed");
    cell.run()
        .expect("the run is verified once each refusal's cause is gone");
    assert_eq!(cell.runs().len(), 1);
}
