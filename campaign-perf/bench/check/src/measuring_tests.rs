use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
use std::os::unix::process::ExitStatusExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::Duration;

use crate::custody::Lock;
use crate::custody_tests::{Scratch, repository};
use crate::measuring::{
    BASE, GATE, Gate, Inputs, MAX_LIMIT_S, Named, Options, RECORD, SHAPE, UNSTOPPED, WORKLOAD,
    admitted, cell, contract, hold, judged, made, measure_command, pinned, placed, private_dir,
    quarantined, recorded, room,
};
use crate::samples::Saturation;
use crate::tree::tree_id;

const BOOT: &str = "0123abcd-0123-4567-89ab-0123456789ab";

const OTHER_BOOT: &str = "fedcba98-0123-4567-89ab-0123456789ab";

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
        "--bytes 1 --seed 1 --limit-s 0",
        "--bytes 1 --seed 1 --limit-s 604801",
        "--bytes 1 --seed 1 --limit-s 18446744073709551615",
    ] {
        assert!(Options::parse(&words(text)).is_err(), "{text}");
    }
    let longest = format!("--bytes 1 --seed 1 --limit-s {MAX_LIMIT_S}");
    assert!(Options::parse(&words(&longest)).is_ok());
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
    let pinned = admitted(&gate(&root, &sys, Duration::ZERO))
        .err()
        .expect("the serial names another volume");
    assert!(pinned.contains("names otherwise"), "{pinned}");
    let serial = Scratch::new("gate-serial");
    let sys = sys_with(&serial, "vol0123456789abcdef0");
    marked(&root, "current", BOOT.as_bytes());
    let marked = admitted(&gate(&root, &sys, Duration::ZERO))
        .err()
        .expect("the mark holds the run");
    assert!(marked.contains("reboot"), "{marked}");
    fs::remove_file(root.join("current").join(UNSTOPPED)).expect("removed");
    assert!(admitted(&gate(&root, &sys, Duration::ZERO)).is_ok());
}

#[test]
fn the_gate_waits_at_most_two_minutes_inside_the_run_s_limit() {
    assert_eq!(crate::measuring::gate_wait(5400), Duration::from_secs(120));
    assert_eq!(crate::measuring::gate_wait(30), Duration::from_secs(30));
}

#[test]
fn a_root_with_too_few_free_bytes_is_refused() {
    let scratch = Scratch::new("room");
    assert_eq!(room(&scratch.0, 1), Ok(()));
    let refusal = room(&scratch.0, u64::MAX).expect_err("too few bytes");
    assert!(refusal.contains("archive and remove"), "{refusal}");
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
}

const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

fn laid_contract(top: &Path) {
    let bench = top.join("campaign-perf/bench");
    fs::create_dir_all(&bench).expect("made");
    fs::write(top.join(WORKLOAD), b"{}\n").expect("written");
    fs::write(top.join(SHAPE), b"{}\n").expect("written");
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
    let found = contract(&top, Some(OsString::from(COMMIT))).expect("the contract's inputs");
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
        manifest: "/m",
        commit: found.named.id(),
        state: &state,
        workload: &found.workload,
        tools: &tools,
        top: &top,
        shape: &found.shape,
    };
    let options = Options {
        bytes: 4096,
        seed: 1,
        limit_s: 60,
    };
    let table = cell(&inputs, &options).expect("the table is made");
    let command = measure_command(
        Path::new("/measure"),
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
