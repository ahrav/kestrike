use super::*;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::CommandExt;

/// Gives `command` a hook that sets its file-size limit to `soft` and
/// `hard` bytes in the forked child, ahead of the exec.
pub(super) fn limit_file_size(command: &mut Command, soft: libc::rlim_t, hard: libc::rlim_t) {
    let limit = libc::rlimit {
        rlim_cur: soft,
        rlim_max: hard,
    };
    // SAFETY: the hook runs in the forked child ahead of its exec. It
    // calls `setrlimit` on `limit`, a value the closure owns; glibc and
    // musl each make one `prlimit64` system call for it, take no lock
    // and allocate nothing. On failure the hook builds its `io::Error`
    // from `errno`, which stores the number inline.
    unsafe {
        command.pre_exec(move || {
            if libc::setrlimit(libc::RLIMIT_FSIZE, &raw const limit) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

#[test]
fn non_utf8_roles_refuse_before_run_allocation() {
    let case = Case::new("non-utf8-roles");
    let output = case
        .command()
        .env(
            "KESTRIKE_HARDWARE_ROLES",
            std::ffi::OsString::from_vec(vec![0xff]),
        )
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("KESTRIKE_HARDWARE_ROLES"));
    assert!(!case.dir(1).exists());
}

#[test]
fn absent_state_is_initialized_and_unmarked_dispose_preserves_state() {
    let case = Case::new("absent-state");
    fs::remove_dir(&case.state).unwrap();
    result(&case.run("exit", 0), 0);
    assert!(case.dir(1).join("ready").exists());
    let unmarked = Case::new("unmarked-dispose");
    assert_eq!(unmarked.dispose("receipt").status.code(), Some(4));
    assert_eq!(fs::read_dir(&unmarked.state).unwrap().count(), 0);
}

#[test]
fn symlinked_state_is_rejected_before_initialization() {
    let case = Case::new("symlink-state");
    let alias = case.root.join("alias");
    std::os::unix::fs::symlink(&case.state, &alias).unwrap();
    let output = case
        .options(&[("--state", Some(alias.to_str().unwrap()))])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(fs::read_dir(&case.state).unwrap().count(), 0);
}

#[test]
fn unsafe_custody_directories_refuse_before_controller_start() {
    for (label, mode) in [
        ("foreign-custody", None),
        ("shared-custody", Some(0o777)),
        ("traversable-custody", Some(0o755)),
        ("group-custody", Some(0o750)),
    ] {
        let case = Case::new(label);
        let custody = if let Some(mode) = mode {
            let path = case.root.join("shared");
            fs::create_dir(&path).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
            path
        } else {
            let custody = PathBuf::from("/var/tmp");
            if fs::metadata(&custody).unwrap().uid() == fs::metadata(&case.state).unwrap().uid() {
                continue;
            }
            custody
        };
        let output = case
            .options(&[("--custody", Some(custody.to_str().unwrap()))])
            .output()
            .unwrap();
        assert_eq!(
            output.status.code(),
            Some(2),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8_lossy(&output.stderr).contains("custody"));
        assert!(!case.dir(1).exists());
    }
}

#[test]
fn sticky_shared_ancestor_accepts_private_custody() {
    let case = Case::new("sticky-custody");
    let shared = case.root.join("shared");
    fs::create_dir(&shared).unwrap();
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o1777)).unwrap();
    let custody = shared.join("custody");
    fs::create_dir(&custody).unwrap();
    fs::set_permissions(&custody, fs::Permissions::from_mode(0o700)).unwrap();
    let output = case
        .options(&[("--custody", Some(custody.to_str().unwrap()))])
        .output()
        .unwrap();
    assert_eq!(result(&output, 0)["class"], "completed");
    assert!(case.dir(1).join("ready").exists());
}

#[test]
fn custody_permission_change_during_controller_run_is_held() {
    let case = Case::new("changed-custody");
    let row = result(&case.run("change-mode", 0), 4);
    assert_eq!(row["class"], "held");
    assert_eq!(row["exit"], 0);
    assert!(row["reason"].as_str().unwrap().contains("custody_scan="));
    assert!(
        row["reason"]
            .as_str()
            .unwrap()
            .contains("custody directory")
    );
    assert_eq!(case.run("exit", 0).status.code(), Some(4));
    assert!(!case.dir(2).exists());
}

#[test]
fn real_lane_marker_holds_an_exit_zero_controller() {
    let case = Case::new("real-lane-marker");
    let custody = case.root.join("custody");
    fs::create_dir(&custody).unwrap();
    fs::set_permissions(&custody, fs::Permissions::from_mode(0o700)).unwrap();
    let record = kestrike_tools::json::parse(
        r#"{"pgid": null, "episode": "fixture", "profile": "profile", "role": "owner", "case": "fixture", "custody": "operator containment pending"}"#,
    )
    .unwrap();
    let kestrike_tools::json::Value::Object(record) = record else {
        panic!("the record is an object")
    };
    kestrike_tools::hardware_host::write_custody_marker(
        &custody,
        "killed-fixture",
        &record,
        Path::new(kestrike_tools::hardware_host::BOOT_ID),
    )
    .unwrap();
    let marker = custody.join("killed-fixture.json");
    let bytes = fs::read(&marker).unwrap();
    let record: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(record["boot"].is_string());
    assert_eq!(record["pgid"], Value::Null);
    assert_eq!(result(&case.run("exit", 0), 4)["class"], "held");
    assert!(case.dir(1).join("ready").exists());
    assert_eq!(fs::read(marker).unwrap(), bytes);
    assert_eq!(case.run("exit", 0).status.code(), Some(4));
    assert!(!case.dir(2).exists());
}

#[test]
fn platform_environment_matches_explicit_and_ambient_selection() {
    for ambient_only in [false, true] {
        let case = Case::new(if ambient_only {
            "ambient-platform"
        } else {
            "explicit-platform"
        });
        let mut command = if ambient_only {
            case.options(&[("--platform", None)])
        } else {
            case.command()
        };
        command.env(
            "KESTRIKE_HARDWARE_PLATFORM",
            if ambient_only { "local" } else { "other" },
        );
        let row = result(&command.output().unwrap(), 0);
        assert_eq!(row["platform"], "local");
        assert_eq!(
            fs::read_to_string(case.dir(1).join("platform")).unwrap(),
            "local"
        );
    }
}

#[test]
fn repeated_ambient_environments_retain_lane_order_and_explicit_override() {
    let case = Case::new("ambient-environments");
    let first = case.root.join("first.json");
    let second = case.root.join("second.json");
    fs::write(&first, "{}").unwrap();
    fs::write(&second, "{}").unwrap();
    let ambient = format!(
        "profile/owner={} profile/owner={}",
        first.display(),
        second.display()
    );
    result(
        &case
            .command()
            .env("KESTRIKE_HARDWARE_ROLES", &ambient)
            .output()
            .unwrap(),
        0,
    );
    assert_eq!(
        fs::read_to_string(case.dir(1).join("roles")).unwrap(),
        ambient
    );
    let environment = format!("owner={}", first.display());
    result(
        &case
            .command()
            .env("KESTRIKE_HARDWARE_ROLES", &ambient)
            .args(["--environment", &environment])
            .output()
            .unwrap(),
        0,
    );
    assert_eq!(
        fs::read_to_string(case.dir(2).join("roles")).unwrap(),
        format!("profile/{environment}")
    );
}

#[test]
fn dispose_refuses_zero_completed_and_absent_runs() {
    let case = Case::new("dispose-refusals");
    result(&case.run("exit", 0), 0);
    for number in [0, 1, 2] {
        let output = Command::new(env!("CARGO_BIN_EXE_campaign"))
            .args(["hardware", "dispose", "--state"])
            .arg(&case.state)
            .args(["--run", &number.to_string(), "--evidence", "receipt"])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        if number == 0 {
            assert!(String::from_utf8_lossy(&output.stderr).contains("positive integer"));
        }
        assert!(!case.dir(number).join("disposition").exists());
    }
    assert_eq!(case.report()["hardware"][0]["disposed"], false);
}

#[test]
fn hardware_controller_inherits_the_launchers_umask() {
    let case = Case::new("inherited-umask");
    let mut command = case.command();
    // SAFETY: the hook runs in the forked child ahead of its exec and
    // calls `umask` alone, which is async-signal-safe, takes a mode by
    // value and always succeeds.
    unsafe {
        command.pre_exec(|| {
            libc::umask(0o027);
            Ok(())
        });
    }
    let output = command.output().unwrap();
    result(&output, 0);
    assert_eq!(
        fs::metadata(case.dir(1).join("cwd")).unwrap().mode() & 0o777,
        0o640
    );
}

#[test]
fn canonical_custody_paths_refuse_alias_spelling_and_missing_parents() {
    for (label, suffix) in [
        ("trailing-custody", "custody/"),
        ("dot-custody", "./custody"),
        ("parent-custody", "state/../custody"),
        ("empty-custody", "state//custody"),
        ("missing-parent", "absent/custody"),
    ] {
        let case = Case::new(label);
        let custody = format!("{}/{suffix}", case.root.display());
        let output = case
            .options(&[("--custody", Some(&custody))])
            .output()
            .unwrap();
        assert_eq!(
            output.status.code(),
            Some(2),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!case.dir(1).exists());
        if label == "missing-parent" {
            assert!(
                String::from_utf8_lossy(&output.stderr)
                    .contains(case.root.join("absent").to_str().unwrap())
            );
            assert!(!case.root.join("absent").exists());
        }
    }
    let case = Case::new("relative-custody");
    assert_eq!(
        case.options(&[("--custody", Some("custody"))])
            .output()
            .unwrap()
            .status
            .code(),
        Some(2)
    );
    assert!(!case.dir(1).exists());
}

#[test]
fn missing_custody_is_private_and_changes_to_the_pin_hold_the_run() {
    let case = Case::new("private-custody");
    let custody = case.root.join("custody");
    assert!(!custody.exists());
    result(&case.run("exit", 0), 0);
    assert_eq!(fs::metadata(&custody).unwrap().mode() & 0o777, 0o700);
    for mode in ["replace-custody", "remove-custody"] {
        let case = Case::new(mode);
        let row = result(&case.run(mode, 0), 4);
        assert_eq!(row["class"], "held");
        assert_eq!(row["exit"], 0);
        assert!(
            row["reason"]
                .as_str()
                .unwrap()
                .contains("custody_marker=unknown")
        );
        // A replaced directory stands again under its name, and a removed
        // one does not.
        let stands = case.root.join("custody").is_dir();
        assert_eq!(stands, mode == "replace-custody", "{mode}");
        assert_eq!(case.run("exit", 0).status.code(), Some(4));
        assert!(!case.dir(2).exists());
    }
}

#[test]
fn sticky_custody_leaf_is_refused_at_admission_and_held_at_termination() {
    let case = Case::new("sticky-leaf-before");
    let custody = case.root.join("custody");
    fs::create_dir(&custody).unwrap();
    fs::set_permissions(&custody, fs::Permissions::from_mode(0o1777)).unwrap();
    assert_eq!(case.run("exit", 0).status.code(), Some(2));
    assert!(!case.dir(1).exists());
    let case = Case::new("sticky-leaf-after");
    let output = case
        .command()
        .env("FAKE_MODE", "change-mode")
        .env("FAKE_CUSTODY_MODE", "1777")
        .output()
        .unwrap();
    assert_eq!(result(&output, 4)["class"], "held");
    // The hold is the sticky leaf's: the controller left the mode it was
    // given.
    let custody = fs::metadata(case.root.join("custody")).unwrap();
    assert_eq!(custody.mode() & 0o7777, 0o1777);
}

#[test]
fn relative_state_is_accepted_and_noncanonical_components_are_refused() {
    let case = Case::new("relative-state");
    let output = case
        .options(&[("--state", Some("state"))])
        .current_dir(&case.root)
        .output()
        .unwrap();
    assert_eq!(result(&output, 0)["class"], "completed");
    for state in [
        format!("{}/", case.state.display()),
        format!("{}/./state", case.root.display()),
        format!("{}/state/../state", case.root.display()),
    ] {
        assert_eq!(
            case.options(&[("--state", Some(&state))])
                .output()
                .unwrap()
                .status
                .code(),
            Some(2)
        );
        assert!(!case.dir(2).exists());
    }
}

#[test]
fn a_pre_go_stop_with_zero_grace_is_interrupted_without_controller_execution() {
    let case = Case::new("pre-go-stop");
    let mut command = case.options(&[("--grace", Some("0"))]);
    // SAFETY: the hook runs in the forked child ahead of its exec. It
    // calls `sigemptyset`, `sigaddset` and `sigprocmask` on a signal set
    // it owns, then `getpid` and `kill`, and each is async-signal-safe.
    // All-zero bytes are a value of `sigset_t`, and `sigemptyset` sets it
    // before a read. On failure the hook builds its `io::Error` from
    // `errno`, which stores the number inline.
    unsafe {
        command.pre_exec(|| {
            let mut term: libc::sigset_t = std::mem::zeroed();
            let failed = libc::sigemptyset(&raw mut term) != 0
                || libc::sigaddset(&raw mut term, libc::SIGTERM) != 0
                || libc::sigprocmask(libc::SIG_BLOCK, &raw const term, std::ptr::null_mut()) != 0
                || libc::kill(libc::getpid(), libc::SIGTERM) != 0;
            if failed {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let output = command.output().unwrap();
    let row = result(&output, 0);
    assert_eq!(row["class"], "interrupted");
    assert_eq!(row["exit"], 125);
    assert_eq!(row["stopped"], true);
    assert!(!case.dir(1).join("ready").exists());
    assert!(!case.dir(1).join("signals").exists());
    assert_eq!(result(&case.run("exit", 0), 0)["class"], "completed");
}

#[test]
fn hardware_state_initialization_and_dispose_raise_small_soft_limits() {
    let case = Case::new("early-file-limit");
    let small = |command: &mut Command| limit_file_size(command, 1, 65_536);
    // A start under the hook reads the two limits for itself: a soft
    // limit that is not small would leave the supervisor nothing to raise.
    let mut witness = Command::new("grep");
    witness.args(["Max file size", "/proc/self/limits"]);
    small(&mut witness);
    let limits = String::from_utf8(witness.output().unwrap().stdout).unwrap();
    let limits: Vec<&str> = limits.split_whitespace().skip(3).collect();
    assert_eq!(limits, ["1", "65536", "bytes"]);
    let mut run = case.command();
    run.env("FAKE_MODE", "marker").env("FAKE_EXIT", "0");
    small(&mut run);
    let row = result(&run.output().unwrap(), 4);
    assert_eq!(row["class"], "held");
    // The hold is the controller's marker: a process below the supervisor
    // that died by SIGXFSZ under the limit would read as held as well,
    // with a signal and no exit.
    assert_eq!(row["exit"], 0);
    assert_eq!(row["signal"], Value::Null);
    let mut dispose = Command::new(env!("CARGO_BIN_EXE_campaign"));
    dispose
        .args(["hardware", "dispose", "--state"])
        .arg(&case.state)
        .args(["--run", "1", "--evidence", "receipt"]);
    small(&mut dispose);
    assert_eq!(result(&dispose.output().unwrap(), 0)["recorded"], true);
}

#[test]
fn hardware_report_requires_its_marker_and_retains_rows_beside_foreign_names() {
    for damaged in [false, true] {
        let case = Case::new(if damaged {
            "damaged-hardware-marker"
        } else {
            "missing-hardware-marker"
        });
        result(&case.run("exit", 0), 0);
        let marker = case.state.join("hardware/.state");
        if damaged {
            fs::write(marker, "damaged").unwrap();
        } else {
            fs::remove_file(marker).unwrap();
        }
        let report = case.report();
        assert_eq!(report["hardware"], json!([]));
        assert_eq!(report["held"][0]["path"], "hardware");
        assert!(report["held"][0]["held_code"].is_string());
    }
    let case = Case::new("foreign-hardware-name");
    result(&case.run("exit", 0), 0);
    fs::create_dir(case.state.join("hardware/runs/bad name")).unwrap();
    let report = case.report();
    assert_eq!(report["hardware"][0]["class"], "completed");
    assert_eq!(report["held"][0]["path"], "hardware/runs/bad name");
    assert!(report["held"][0]["held_code"].is_string());
}

#[test]
fn startup_refuses_a_hard_limit_smaller_than_the_state_marker() {
    let case = Case::new("tiny-hard-limit");
    fs::remove_dir(&case.state).unwrap();
    let mut command = case.command();
    limit_file_size(&mut command, 1, 1);
    let output = command.output().unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("file-size hard limit"));
    assert!(!case.state.exists());
}

#[test]
fn dispose_preserves_an_absent_or_unmarked_hardware_store() {
    let case = Case::alone("dispose-store-preservation");
    drop(Store::open(&case.state).unwrap());
    assert_eq!(case.dispose("receipt").status.code(), Some(2));
    let hardware = case.state.join("hardware");
    assert!(!hardware.exists());
    fs::create_dir(&hardware).unwrap();
    fs::set_permissions(&hardware, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(case.dispose("receipt").status.code(), Some(4));
    assert!(!hardware.join(".state").exists());
}

#[test]
fn a_regular_custody_parent_is_rejected_before_allocation() {
    let case = Case::new("regular-custody-parent");
    let parent = case.root.join("parent");
    fs::write(&parent, "regular file").unwrap();
    let custody = parent.join("custody");
    let output = case
        .options(&[("--custody", Some(custody.to_str().unwrap()))])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains(parent.to_str().unwrap()));
    assert!(!case.dir(1).exists());
}

#[test]
fn terminal_listing_permission_failure_is_held() {
    let case = Case::new("terminal-list-permission");
    if fs::metadata(&case.state).unwrap().uid() == 0 {
        return;
    }
    let output = case
        .command()
        .env("FAKE_MODE", "change-mode")
        .env("FAKE_CUSTODY_MODE", "300")
        .output()
        .unwrap();
    let custody = case.root.join("custody");
    let left = fs::metadata(&custody).unwrap().mode() & 0o7777;
    fs::set_permissions(&custody, fs::Permissions::from_mode(0o700)).unwrap();
    // The controller left the directory unlistable, so the hold is the
    // failed listing's.
    assert_eq!(left, 0o300);
    let row = result(&output, 4);
    assert_eq!(row["class"], "held");
    assert_eq!(row["exit"], 0);
    assert!(
        row["reason"]
            .as_str()
            .unwrap()
            .contains("custody_marker=unknown")
    );
    assert_eq!(case.run("exit", 0).status.code(), Some(4));
    assert!(!case.dir(2).exists());
}

#[test]
fn report_orders_runs_numerically_and_held_entries_by_name() {
    let case = Case::new("report-ordering");
    result(&case.run("exit", 0), 0);
    for name in ["10000", "9999", "z name", "a name"] {
        fs::create_dir(case.state.join("hardware/runs").join(name)).unwrap();
    }
    let report = case.report();
    let runs: Vec<_> = report["hardware"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["run"].as_str().unwrap())
        .collect();
    assert_eq!(runs, ["0001", "9999", "10000"]);
    assert_eq!(report["held"][0]["path"], "hardware/runs/a name");
    assert_eq!(report["held"][1]["path"], "hardware/runs/z name");
}
