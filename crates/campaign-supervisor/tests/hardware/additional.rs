use super::*;

#[test]
fn malformed_hardware_directory_reports_a_held_row() {
    let case = Case::new("report-malformed-directory");
    result(&case.run("exit", 0), 0);
    fs::create_dir(case.state.join("hardware/runs/abc")).unwrap();
    let report = case.report();
    assert_eq!(
        report["held"],
        json!([{"held_code": "binding", "path": "hardware/runs/abc", "reason": "invalid hardware run directory abc"}])
    );
    assert_eq!(report["hardware"][0]["class"], "completed");
}

#[test]
fn hardware_report_preserves_scan_bound_as_exit_four() {
    let case = Case::new("report-scan-bound");
    result(&case.run("exit", 0), 0);
    let runs = case.state.join("hardware/runs");
    for index in 2..=campaign_supervisor::SCAN_BOUND + 1 {
        fs::write(runs.join(format!("{index:04}")), []).unwrap();
    }
    let output = case.report_output();
    assert_eq!(
        output.status.code(),
        Some(4),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stdout.is_empty());
}

#[test]
fn unknown_platform_row_is_gated_without_controller_spawn() {
    let case = Case::new("platform-absent");
    let output = case
        .options(&[("--platform", Some("absent"))])
        .output()
        .unwrap();
    let row = result(&output, 1);
    assert_eq!(row["class"], "gated");
    assert!(row["reason"].as_str().unwrap().contains("undeclared"));
    assert!(!case.dir(1).join("ready").exists());
}

use std::io::Write;

#[test]
fn malformed_ambient_platform_is_rejected_before_run_allocation() {
    let case = Case::new("ambient-platform-ascii");
    let output = case
        .options(&[("--platform", None)])
        .env("KESTRIKE_HARDWARE_PLATFORM", "invalid\nplatform")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(!case.dir(1).exists());
}

#[test]
fn both_gates_require_the_go_byte_before_exec() {
    let _case = Case::new("both-gates");
    for gate in ["gate", "hardware-gate"] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_campaign"))
            .args([gate, "--", "/bin/sh", "-c", "printf launched"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(b"X").unwrap();
        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(125));
        assert!(output.stdout.is_empty());
    }
}

#[test]
fn a_released_gate_whose_parent_death_signal_is_unset_exits_125_ahead_of_its_program() {
    let _case = Case::new("unarmed-gate");
    let mut child = Command::new(env!("CARGO_BIN_EXE_campaign"))
        .args(["gate", "--", "/bin/sh", "-c", "printf launched"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"G").unwrap();
    let output = child.wait_with_output().unwrap();
    let line = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(125), "{line}");
    assert!(output.stdout.is_empty());
    assert!(
        line.starts_with("campaign gate: ") && line.contains("parent-death signal reads 0"),
        "{line}"
    );
}

/// A controller command that starts with SIGTERM pending, so it withholds
/// the go byte, under a seccomp filter that answers each read of standard
/// input with `EINTR`. The gate inherits the filter, so each `read` of its
/// go byte returns `EINTR`. With `unkillable`, the filter also answers
/// each `kill` with `EPERM`; the hook sends the pending SIGTERM ahead of
/// the filter.
fn stuck_gate(case: &Case, unkillable: bool) -> Command {
    use std::os::unix::process::CommandExt;
    let statement = |code: u32, jt: u8, jf: u8, k: u32| libc::sock_filter {
        code: u16::try_from(code).unwrap(),
        jt,
        jf,
        k,
    };
    let (load, equal) = (
        libc::BPF_LD | libc::BPF_W | libc::BPF_ABS,
        libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K,
    );
    let answer = |errno: libc::c_int| libc::SECCOMP_RET_ERRNO | u32::try_from(errno).unwrap();
    // The call's number is at offset 0 of the filter's data. The low word
    // of its first argument is at offset 16 on a little-endian target and
    // at offset 20 on a big-endian one.
    let low = if cfg!(target_endian = "big") { 20 } else { 16 };
    let refused = if unkillable {
        u32::try_from(libc::SYS_kill).unwrap()
    } else {
        u32::MAX
    };
    let filter = [
        statement(load, 0, 0, 0),
        statement(equal, 5, 0, refused),
        statement(equal, 0, 3, u32::try_from(libc::SYS_read).unwrap()),
        statement(load, 0, 0, low),
        statement(equal, 0, 1, 0),
        statement(libc::BPF_RET, 0, 0, answer(libc::EINTR)),
        statement(libc::BPF_RET, 0, 0, libc::SECCOMP_RET_ALLOW),
        statement(libc::BPF_RET, 0, 0, answer(libc::EPERM)),
    ];
    let mut command = case.options(&[("--grace", Some("0"))]);
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    // SAFETY: the hook runs in the forked child ahead of its exec. The
    // hook passes `PR_SET_NO_NEW_PRIVS` arguments by value and keeps
    // `program` and `filter` live through `libc::syscall`.
    unsafe {
        command.pre_exec(move || {
            let mut filter = filter;
            let program = libc::sock_fprog {
                len: 8,
                filter: filter.as_mut_ptr(),
            };
            let mut term: libc::sigset_t = std::mem::zeroed();
            let (set, none): (libc::c_ulong, libc::c_ulong) = (1, 0);
            let mode = libc::c_ulong::from(libc::SECCOMP_SET_MODE_FILTER);
            let failed = libc::sigemptyset(&raw mut term) != 0
                || libc::sigaddset(&raw mut term, libc::SIGTERM) != 0
                || libc::sigprocmask(libc::SIG_BLOCK, &raw const term, std::ptr::null_mut()) != 0
                || libc::kill(libc::getpid(), libc::SIGTERM) != 0
                || libc::prctl(libc::PR_SET_NO_NEW_PRIVS, set, none, none, none) != 0
                || libc::syscall(libc::SYS_seccomp, mode, none, &raw const program) != 0;
            if failed {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    command
}

/// Runs `command` to its end and returns its output and the time it took.
/// A controller still running at 60 s is killed and fails the case.
fn bounded(mut command: Command) -> (Output, Duration) {
    let began = Instant::now();
    let mut controller = command.spawn().unwrap();
    let deadline = began + Duration::from_secs(60);
    while controller.try_wait().unwrap().is_none() {
        if Instant::now() >= deadline {
            let killed = controller.kill().and_then(|()| controller.wait());
            panic!("the controller waits on its unreleased gate past 60 s: {killed:?}");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    (controller.wait_with_output().unwrap(), began.elapsed())
}

#[test]
fn an_unreleased_gate_that_never_reads_its_input_is_killed_within_a_bound_and_held() {
    let case = Case::new("stuck-gate");
    let (output, took) = bounded(stuck_gate(&case, false));
    let row = result(&output, 4);
    assert_eq!(row["class"], "held");
    assert_eq!(row["signal"], 9);
    assert_eq!(row["exit"], Value::Null);
    assert_eq!(row["stopped"], true);
    assert!(!case.dir(1).join("ready").exists());
    assert!(
        took >= Duration::from_secs(5) && took < Duration::from_secs(25),
        "one bound ahead of the kill: {took:?}"
    );
}

#[test]
fn an_unreleased_gate_that_outlives_its_kill_leaves_the_run_held_behind_two_bounds() {
    let case = Case::new("unkillable-gate");
    let (output, took) = bounded(stuck_gate(&case, true));
    let row = result(&output, 4);
    assert_eq!(row["class"], "held");
    assert_eq!(row["signal"], Value::Null);
    assert_eq!(row["exit"], Value::Null);
    assert_eq!(row["stopped"], true);
    assert!(!case.dir(1).join("ready").exists());
    assert!(
        took >= Duration::from_secs(10) && took < Duration::from_secs(30),
        "two bounds around the refused kill: {took:?}"
    );
}

fn recorded(dir: &Path) -> Vec<std::ffi::OsString> {
    use std::os::unix::ffi::OsStrExt;
    let bytes = fs::read(dir.join("argv")).unwrap();
    let words = bytes
        .strip_suffix(b"\0")
        .expect("each argument ends with a NUL byte");
    words
        .split(|byte| *byte == 0)
        .map(|word| std::ffi::OsStr::from_bytes(word).to_owned())
        .collect()
}

#[test]
fn current_controller_parsers_accept_recorded_sweep_and_episode_argv() {
    use kestrike_tools::args::Parsed;
    use kestrike_tools::shell;
    use kestrike_tools::text::Text;

    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for kind in ["sweep", "episode"] {
        let mut case = Case::new(&format!("real-parser-{kind}"));
        let quoted = case.root.join("fake 'quoted launcher.sh");
        fs::rename(&case.lane, &quoted).unwrap();
        case.lane = quoted;
        let mut command = case.command();
        if kind == "episode" {
            let manifest = case.root.join("fis.json");
            fs::write(
                &manifest,
                r#"{"profiles":{"profile":{"lane":{"profile":"profile"}}}}"#,
            )
            .unwrap();
            command
                .arg("--operator")
                .arg(case.root.join("operator.json"))
                .arg("--fis")
                .arg(&case.fis)
                .arg("--fis-manifest")
                .arg(&manifest);
        }
        result(&command.output().unwrap(), 0);
        if kind == "episode" {
            let argv = recorded(&case.dir(1));
            assert_eq!(
                argv.first().and_then(|word| word.to_str()),
                Some("fis-controller")
            );
            let Parsed::Run(read) =
                kestrike_tools::fis_controller::read(&repository, &Vec::new(), &argv[1..])
            else {
                panic!("the tool's reader refuses the recorded arguments {argv:?}");
            };
            assert_eq!(
                shell::split(read.lane()).expect("the lane splits"),
                [
                    Text::from("bash"),
                    Text::from_os(case.lane.as_os_str()),
                    Text::from("hardware-lane")
                ]
            );
            continue;
        }
        let argv = fs::read(case.dir(1).join("argv.json")).unwrap();
        let argv: Vec<String> = serde_json::from_slice(&argv).unwrap();
        assert_eq!(argv.first().map(String::as_str), Some("sweep"));
        let taken = [
            "--manifest",
            "--platform",
            "--artifacts",
            "--custody",
            "--budget-seconds",
            "--cargo",
        ];
        for word in argv.iter().map(String::as_str) {
            assert!(!word.starts_with("--") || taken.contains(&word), "{word}");
        }
    }
}

#[test]
fn the_hardware_lane_parser_refuses_a_fleet_command() {
    let _case = Case::new("real-parser-fleet");
    let root =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../kestrike-tools/src/tools/hardware_lane.rs");
    let text = fs::read_to_string(&root).unwrap();
    assert!(
        !text.contains("fleet"),
        "the lane's tool holds the word fleet"
    );
    assert!(
        text.contains("{run,judge,sweep,platform}"),
        "the tool's commands"
    );
}

fn names(directory: &Path) -> Vec<std::ffi::OsString> {
    let mut names: Vec<_> = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    names.sort();
    names
}

#[test]
fn a_fleet_target_is_refused_before_it_stages_or_launches() {
    let refusal =
        "campaign hardware: --fleet is refused: the hardware lane holds no fleet command\n";
    let document =
        r#"{"workload":{"profile":"profile"},"hosts":{"a":{}},"deadlines":{"grace_seconds":1}}"#;
    let every_option = [
        "--profile",
        "--platform",
        "--wall",
        "--grace",
        "--manifest",
        "--lane",
        "--custody",
    ]
    .map(|option| (option, None));
    for (row, written, operator, alone) in [
        ("document", true, false, false),
        ("operator", true, true, false),
        ("no-file", false, false, false),
        ("alone", true, false, true),
    ] {
        let case = Case::new(&format!("fleet-refused-{row}"));
        let manifest = case.root.join("fleet.json");
        if written {
            create(&manifest, document);
        }
        let lane = case.root.join("lane.sh");
        create(&lane, ": > \"${0%/*}/launched\"\n");
        // The witness is live: started as the supervisor starts a lane,
        // the text leaves `launched` in the case's root.
        let started = Command::new("bash")
            .arg(&lane)
            .args(["hardware-lane", "fleet"])
            .status()
            .unwrap();
        assert!(started.success(), "{row}");
        fs::remove_file(case.root.join("launched")).expect("the lane's text leaves its witness");
        let mut command = if alone {
            case.options(&every_option)
        } else {
            case.options(&[("--lane", lane.to_str())])
        };
        command.arg("--fleet").arg(&manifest);
        if operator {
            command
                .arg("--operator")
                .arg(case.root.join("operator.json"));
        }
        let output = command.output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert_eq!(output.status.code(), Some(2), "{row}: {stderr}{stdout}");
        assert!(stdout.is_empty(), "{row}: {stdout}");
        assert_eq!(stderr, refusal, "{row}");
        let hardware = case.state.join("hardware");
        assert_eq!(names(&hardware), [".staging", ".state"], "{row}");
        assert!(names(&hardware.join(".staging")).is_empty(), "{row}");
        assert!(!case.root.join("launched").exists(), "{row}");
    }
    let case = Case::new("fleet-refused-held");
    result(&case.run("marker", 0), 4);
    let manifest = case.root.join("fleet.json");
    create(&manifest, document);
    let fleet = || {
        case.command()
            .arg("--fleet")
            .arg(&manifest)
            .output()
            .unwrap()
    };
    let output = fleet();
    assert_eq!(
        output.status.code(),
        Some(4),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!case.dir(2).exists());
    result(&case.dispose("contained: operator log /evidence/host"), 0);
    let output = fleet();
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(String::from_utf8_lossy(&output.stderr), refusal);
    assert!(!case.dir(2).exists());
    let case = Case::new("fleet-refused-twice");
    let output = case
        .command()
        .args(["--fleet", "one.json", "--fleet", "two.json"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        "campaign hardware: unknown or repeated --fleet\n"
    );
    assert!(!case.state.join("hardware").exists());
}

#[test]
fn stored_fleet_runs_are_reported_admitted_by_class_and_disposed() {
    for (code, class) in [(2, "rejected"), (4, "held")] {
        let case = Case::alone(&format!("fleet-stored-{class}"));
        let held = class == "held";
        result(&case.run("exit", code), if held { 4 } else { 1 });
        let store = Store::open(&case.state.join("hardware")).unwrap();
        let runs = store
            .open_dir(store.root(), &Name::new("runs").unwrap())
            .unwrap()
            .unwrap();
        let run = store
            .open_dir(&runs, &Name::new("0001").unwrap())
            .unwrap()
            .unwrap();
        for phase in ["intent", "started", "finished"] {
            let name = Name::new(phase).unwrap();
            let mut record = store
                .read_record::<Hardware>(&run, &name)
                .unwrap()
                .unwrap()
                .record()
                .clone();
            record.kind = campaign_supervisor::record::HardwareKind::Fleet;
            record.custody_directory = None;
            fs::remove_file(case.dir(1).join(phase)).unwrap();
            store.create_record(&run, &name, &record).unwrap();
        }
        drop(store);
        let stored = &case.report()["hardware"][0];
        assert_eq!(stored["kind"], "fleet");
        assert_eq!(stored["phase"], "finished");
        assert_eq!(stored["exit"], code);
        assert_eq!(stored["class"], class);
        if held {
            assert_eq!(case.run("exit", 0).status.code(), Some(4));
            assert!(!case.dir(2).exists());
            result(&case.dispose("contained: operator log /evidence/host"), 0);
        }
        assert_eq!(result(&case.run("exit", 0), 0)["class"], "completed");
        assert!(case.dir(2).join("ready").exists());
    }
}

#[test]
fn ambient_role_files_pass_through_and_unprovisioned_sweeps_start_nothing() {
    let case = Case::new("ambient-pass");
    let output = case
        .command()
        .env("KESTRIKE_HARDWARE_ROLES", "profile/owner=/ambient.env")
        .output()
        .unwrap();
    result(&output, 0);
    assert_eq!(
        fs::read_to_string(case.dir(1).join("roles")).unwrap(),
        "profile/owner=/ambient.env"
    );
    let case = Case::new("ambient-missing");
    let output = case
        .command()
        .env("KESTRIKE_HARDWARE_ROLES", "foreign/x")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(!case.dir(1).exists());
}

#[test]
fn hardware_gate_exec_failure_records_exit_125_without_controller_spawn() {
    let case = Case::new("gate-exec-failure");
    let output = case.command().env("PATH", "/nonexistent").output().unwrap();
    let row = result(&output, 1);
    assert_eq!(row["exit"], 125);
    assert_eq!(row["class"], "infrastructure");
    assert!(!case.dir(1).join("ready").exists());
}

#[test]
fn controller_owned_fifo_and_receipt_preserve_the_authoritative_exit() {
    let case = Case::new("controller-records");
    let output = case.run("controller-records", 0);
    assert_eq!(result(&output, 0)["class"], "completed");
    assert!(case.dir(1).join("artifacts/close.pipe").exists());
    assert_eq!(
        fs::read(case.dir(1).join("artifacts/receipt.json")).unwrap(),
        b"{\"controller\":\"authoritative\"}\n"
    );
    assert_eq!(case.report()["hardware"][0]["class"], "completed");
}

#[test]
fn provisioned_roles_override_environments_and_malformed_inputs_start_nothing() {
    let case = Case::new("role-override");
    let output = case
        .command()
        .env(
            "KESTRIKE_HARDWARE_ROLES",
            "profile/owner=/ambient.env foreign/client=/other.env",
        )
        .args(["--environment", "owner=/operator.env"])
        .output()
        .unwrap();
    result(&output, 0);
    assert_eq!(
        fs::read_to_string(case.dir(1).join("roles")).unwrap(),
        "profile/owner=/operator.env"
    );
    for (index, environment) in [
        "owner=relative",
        "other=/absolute.env",
        "owner=/file with space",
    ]
    .into_iter()
    .enumerate()
    {
        let case = Case::new(&format!("environment-refused-{index}"));
        let output = case
            .command()
            .args(["--environment", environment])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert!(!case.dir(1).exists());
    }
    let case = Case::new("fleet-empty");
    let output = case.command().args(["--fleet", ""]).output().unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(!case.state.join("hardware").exists());
}

#[test]
fn self_exited_controller_leaves_its_group_member_unsignalled() {
    let case = Case::new("self-exit-member");
    let output = case.command().env("FAKE_MEMBER", "1").output().unwrap();
    assert_eq!(result(&output, 0)["class"], "completed");
    wait(&case.dir(1).join("member-ready"));
    assert!(!case.dir(1).join("member-signals").exists());
    assert!(!case.dir(1).join("member-exit").exists());
    fs::write(case.dir(1).join("release"), "go").unwrap();
    wait(&case.dir(1).join("member-exit"));
    assert!(!case.dir(1).join("member-signals").exists());
}

#[test]
fn missing_lifecycle_prerequisites_hold_without_repair() {
    let case = Case::new("missing-phase");
    result(&case.run("exit", 0), 0);
    fs::remove_file(case.dir(1).join("started")).unwrap();
    let finished = fs::read(case.dir(1).join("finished")).unwrap();
    assert_eq!(case.run("exit", 0).status.code(), Some(4));
    assert_eq!(fs::read(case.dir(1).join("finished")).unwrap(), finished);
    assert!(!case.dir(2).exists());
}

#[test]
fn started_run_disposal_reconciles_directly_and_records_evidence_only() {
    let case = Case::new("dispose-started");
    let mut supervisor = case
        .options(&[("--wall", Some("10"))])
        .env("FAKE_MODE", "linger")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    wait(&case.dir(1).join("ready"));
    supervisor.kill().unwrap();
    supervisor.wait().unwrap();
    result(&case.dispose("host contained, see log /evidence/host"), 0);
    let envelope: Value =
        serde_json::from_slice(&fs::read(case.dir(1).join("disposition")).unwrap()).unwrap();
    assert_eq!(
        envelope["record"],
        json!({"run": 1, "evidence": "host contained, see log /evidence/host"})
    );
    assert_eq!(case.report()["hardware"][0]["class"], "held");
    assert!(!case.dir(1).join("signals").exists());
    result(&case.run("exit", 0), 0);
    fs::write(case.dir(1).join("release"), "go").unwrap();
    wait(&case.dir(1).join("exit-marker"));
}

#[test]
fn mismatched_disposition_refuses_replacement_and_every_successor() {
    let case = Case::alone("disposition-number");
    result(&case.run("marker", 0), 4);
    let store = Store::open(&case.state.join("hardware")).unwrap();
    let runs = store
        .open_dir(store.root(), &Name::new("runs").unwrap())
        .unwrap()
        .unwrap();
    let dir = store
        .open_dir(&runs, &Name::new("0001").unwrap())
        .unwrap()
        .unwrap();
    let record = HardwareDisposition::new(
        2,
        campaign_supervisor::record::Text::new("evidence").unwrap(),
    )
    .unwrap();
    store
        .create_record(&dir, &Name::new("disposition").unwrap(), &record)
        .unwrap();
    drop(store);
    let bytes = fs::read(case.dir(1).join("disposition")).unwrap();
    assert_eq!(case.dispose("replacement").status.code(), Some(4));
    assert_eq!(fs::read(case.dir(1).join("disposition")).unwrap(), bytes);
    assert_eq!(case.run("exit", 0).status.code(), Some(4));
    assert!(!case.dir(2).exists());
}

impl Case {
    pub fn options(&self, replacements: &[(&str, Option<&str>)]) -> Command {
        let base = self.command();
        let args: Vec<_> = base.get_args().collect();
        let mut command = Command::new(base.get_program());
        let mut index = 0;
        while index < args.len() {
            if let Some((_, value)) = replacements.iter().find(|(key, _)| args[index] == *key) {
                if let Some(value) = value {
                    command.arg(args[index]).arg(value);
                }
                index += 2;
            } else {
                command.arg(args[index]);
                index += 1;
            }
        }
        command.env_remove("KESTRIKE_HARDWARE_ROLES");
        command
    }
    pub(super) fn report_output(&self) -> Output {
        Command::new(env!("CARGO_BIN_EXE_campaign"))
            .args(["report", "--state"])
            .arg(&self.state)
            .output()
            .unwrap()
    }
}

#[test]
fn wall_stop_delivers_one_sigterm_and_holds_live_custody() {
    let case = Case::new("wall");
    let output = case
        .options(&[("--wall", Some("5"))])
        .env("FAKE_MODE", "linger-marker")
        .output()
        .unwrap();
    assert!(
        case.dir(1).join("ready").exists(),
        "controller startup witness"
    );
    let row = result(&output, 4);
    assert_eq!(row["class"], "held");
    assert_eq!(row["stopped"], true);
    wait_for_line(&case.dir(1).join("signals"));
    assert_eq!(
        fs::read_to_string(case.dir(1).join("signals")).unwrap(),
        "15\n"
    );
    assert!(case.root.join("custody/held.json").exists());
    assert!(!case.dir(1).join("exit-marker").exists());
    fs::write(case.dir(1).join("release"), "go").unwrap();
    wait(&case.dir(1).join("exit-marker"));
}

#[test]
fn stopped_controller_exit_preserves_status_and_interruption() {
    let case = Case::new("stopped-exit");
    let output = case
        .options(&[("--wall", Some("5"))])
        .env("FAKE_MODE", "term-exit")
        .output()
        .unwrap();
    assert!(
        case.dir(1).join("ready").exists(),
        "controller startup witness"
    );
    let row = result(&output, 1);
    assert_eq!(row["class"], "interrupted");
    assert_eq!(row["exit"], 3);
    assert_eq!(row["stopped"], true);
    assert_eq!(
        fs::read_to_string(case.dir(1).join("signals")).unwrap(),
        "15\n"
    );
}

#[test]
fn unreadable_custody_holds_and_lock_file_allows_completion() {
    let case = Case::new("unlisted");
    fs::write(case.root.join("custody"), "a regular file").unwrap();
    assert_eq!(case.run("exit", 0).status.code(), Some(2));
    assert!(!case.dir(1).exists());
    let case = Case::new("lock-file");
    fs::create_dir(case.root.join("custody")).unwrap();
    fs::set_permissions(case.root.join("custody"), fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(case.root.join("custody/fis.lock"), "reservation").unwrap();
    assert_eq!(result(&case.run("exit", 0), 0)["class"], "completed");
}

#[test]
fn sweep_argv_and_environment_are_exact() {
    let case = Case::new("argv-sweep");
    result(&case.run("exit", 0), 0);
    let dir = case.dir(1);
    assert_eq!(
        fs::read_to_string(dir.join("cwd")).unwrap(),
        std::env::current_dir().unwrap().to_str().unwrap()
    );
    let argv: Value = serde_json::from_slice(&fs::read(dir.join("argv.json")).unwrap()).unwrap();
    assert_eq!(
        argv,
        json!([
            "sweep",
            "--manifest",
            case.manifest,
            "--platform",
            "local",
            "--artifacts",
            dir.join("artifacts"),
            "--custody",
            case.root.join("custody"),
            "--cargo",
            "cargo",
            "--budget-seconds",
            "30"
        ])
    );
    assert_eq!(
        fs::read_to_string(dir.join("roles")).unwrap(),
        "profile/owner"
    );
    let case = Case::new("no-sweep-grace");
    let output = case.options(&[("--grace", None)]).output().unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(!case.dir(1).exists());
}

#[test]
fn fis_episode_argv_uses_mapped_profile_default_grace_and_quoted_lane() {
    let case = Case::new("argv-fis");
    let fis_manifest = case.root.join("fis.json");
    let operator = case.root.join("operator.json");
    fs::write(
        &fis_manifest,
        r#"{"profiles":{"fis":{"lane":{"profile":"profile"}}}}"#,
    )
    .unwrap();
    let output = case
        .options(&[("--grace", None), ("--profile", Some("fis"))])
        .arg("--operator")
        .arg(&operator)
        .arg("--fis-manifest")
        .arg(&fis_manifest)
        .arg("--fis")
        .arg(&case.fis)
        .output()
        .unwrap();
    let row = result(&output, 0);
    assert_eq!(row["class"], "completed");
    assert_eq!(row["kind"], "episode");
    assert_eq!(
        fs::read_to_string(case.dir(1).join("platform")).unwrap(),
        "local"
    );
    let dir = case.dir(1);
    let argv = Value::from(
        recorded(&dir)
            .into_iter()
            .map(|word| word.into_string().expect("each argument is UTF-8"))
            .collect::<Vec<_>>(),
    );
    assert_eq!(
        argv,
        json!([
            "fis-controller",
            "episode",
            "--profile",
            "fis",
            "--operator",
            operator,
            "--manifest",
            fis_manifest,
            "--hardware-manifest",
            case.manifest,
            "--custody",
            case.root.join("custody"),
            "--artifacts",
            dir.join("artifacts"),
            "--observer",
            dir.join("observer"),
            "--kill-grace-seconds",
            "900",
            "--lane",
            format!("bash '{}' hardware-lane", case.lane.display())
        ])
    );
}

#[test]
fn fis_episode_argv_names_no_lane_where_the_operator_gave_none() {
    let case = Case::new("argv-fis-no-lane");
    let fis_manifest = case.root.join("fis.json");
    fs::write(
        &fis_manifest,
        r#"{"profiles":{"fis":{"lane":{"profile":"profile"}}}}"#,
    )
    .unwrap();
    let output = case
        .options(&[("--profile", Some("fis")), ("--lane", None)])
        .arg("--operator")
        .arg(case.root.join("operator.json"))
        .arg("--fis-manifest")
        .arg(&fis_manifest)
        .arg("--fis")
        .arg(&case.fis)
        .output()
        .unwrap();
    assert_eq!(result(&output, 0)["kind"], "episode");
    let argv = recorded(&case.dir(1));
    assert_eq!(argv[..2], ["fis-controller", "episode"]);
    assert_eq!(argv[argv.len() - 2..], ["--kill-grace-seconds", "0.2"]);
    assert!(!argv.iter().any(|word| word == "--lane"), "{argv:?}");
}

#[test]
fn hardware_lock_is_independent_parent_startup_preserves_subtree_and_census_counts_it() {
    let case = Case::alone("independent");
    let parent = Store::open(&case.state).unwrap();
    assert_eq!(result(&case.run("exit", 0), 0)["class"], "completed");
    let before = parent.usage(65_536).unwrap();
    let staging = case.state.join("hardware/.staging/pending");
    let bytes = b"hardware staged evidence";
    fs::write(&staging, bytes).unwrap();
    let after = parent.usage(65_536).unwrap();
    assert_eq!(after.bytes - before.bytes, bytes.len() as u64);
    assert_eq!(after.inodes - before.inodes, 1);
    drop(parent);
    drop(Store::open(&case.state).unwrap());
    assert_eq!(fs::read(&staging).unwrap(), bytes);
    let finished = fs::read(case.dir(1).join("finished")).unwrap();
    let hardware = Store::open(&case.state.join("hardware")).unwrap();
    assert_eq!(case.report_output().status.code(), Some(3));
    assert_eq!(fs::read(case.dir(1).join("finished")).unwrap(), finished);
    drop(hardware);
    assert_eq!(case.report()["hardware"][0]["class"], "completed");
}

#[test]
fn competing_hardware_admission_is_busy_and_starts_nothing() {
    let case = Case::new("competing");
    let supervisor = case
        .options(&[("--wall", Some("10"))])
        .env("FAKE_MODE", "linger")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    wait(&case.dir(1).join("ready"));
    assert_eq!(case.run("exit", 0).status.code(), Some(3));
    assert_eq!(case.report_output().status.code(), Some(3));
    assert!(!case.dir(2).exists());
    fs::write(case.dir(1).join("release"), "go").unwrap();
    assert_eq!(
        result(&supervisor.wait_with_output().unwrap(), 0)["class"],
        "completed"
    );
}

#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn hardware_and_dispatch_run_concurrently() {
    let case = Case::new("dispatch-concurrent");
    let supervisor = case
        .options(&[("--wall", Some("10"))])
        .env("FAKE_MODE", "linger")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    wait(&case.dir(1).join("ready"));
    let delegated = std::env::var_os("CAMPAIGN_CGROUP_ROOT").expect("delegated custody scope");
    let root = PathBuf::from(delegated).join(format!(
        "hardware-dispatch-concurrent-{}",
        std::process::id()
    ));
    fs::create_dir(&root).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_campaign"))
        .args(["dispatch", "--state"])
        .arg(&case.state)
        .arg("--archive")
        .arg(case.root.join("unused-archive"))
        .arg("--cgroup-root")
        .arg(&root)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!case.dir(1).join("exit-marker").exists());
    fs::write(case.dir(1).join("release"), "go").unwrap();
    assert_eq!(
        result(&supervisor.wait_with_output().unwrap(), 0)["class"],
        "completed"
    );
    fs::remove_dir(root.join("controller")).unwrap();
    fs::remove_dir(root).unwrap();
}

#[test]
fn intent_only_reconciles_unrun_empty_admission_allows_retry_and_wrong_number_holds() {
    let case = Case::alone("intent-only");
    result(&case.run("exit", 0), 0);
    fs::remove_file(case.dir(1).join("started")).unwrap();
    fs::remove_file(case.dir(1).join("finished")).unwrap();
    fs::create_dir(case.dir(2)).unwrap();
    let snapshot = case.report();
    assert_eq!(snapshot["hardware"][0]["class"], "unrun");
    assert_eq!(snapshot["hardware"][0]["phase"], "intent");
    assert!(!case.dir(1).join("finished").exists());
    result(&case.run("exit", 0), 0);
    assert_eq!(case.report()["hardware"][0]["class"], "unrun");
    assert_eq!(case.report()["hardware"][1]["class"], "unrun");
    assert!(case.dir(3).join("ready").exists());
    let store = Store::open(&case.state.join("hardware")).unwrap();
    let runs = store
        .open_dir(store.root(), &Name::new("runs").unwrap())
        .unwrap()
        .unwrap();
    let run = store
        .open_dir(&runs, &Name::new("0003").unwrap())
        .unwrap()
        .unwrap();
    let mut record = store
        .read_record::<Hardware>(&run, &Name::new("finished").unwrap())
        .unwrap()
        .unwrap()
        .record()
        .clone();
    record.number = 9;
    fs::remove_file(case.dir(3).join("finished")).unwrap();
    store
        .create_record(&run, &Name::new("finished").unwrap(), &record)
        .unwrap();
    drop(store);
    assert_eq!(case.run("exit", 0).status.code(), Some(4));
    assert!(!case.dir(4).exists());
    assert_eq!(case.report()["hardware"][2]["class"], "held");
}

fn configure(case: &Case, overrides: &[(&str, u64)]) {
    let mut settings = std::collections::BTreeMap::from([
        ("slots", 1),
        ("reserve_slots", 1),
        ("cores", 4),
        ("memory", 1024),
        ("cpu", 60),
        ("tree_memory", 128),
        ("attempt_output", 100),
        ("attempt_inodes", 10),
        ("wall", 60),
        ("processes", 64),
        ("artifact_bytes", 50_000_000),
        ("artifact_inodes", 100),
        ("backlog", 10),
        ("retained_builds", 1),
    ]);
    settings.extend(overrides.iter().copied());
    let config = campaign_supervisor::record::Configuration::new(
        settings
            .into_iter()
            .map(|(key, value)| (campaign_supervisor::record::Text::new(key).unwrap(), value))
            .collect(),
    )
    .unwrap();
    let store = Store::open(&case.state).unwrap();
    store
        .create_record(store.root(), &Name::new("config.json").unwrap(), &config)
        .unwrap();
}

fn fill(case: &Case, count: usize) {
    let filler = case.state.join("filler");
    fs::create_dir(&filler).unwrap();
    for index in 0..count {
        fs::write(filler.join(index.to_string()), b"").unwrap();
    }
}

#[test]
fn campaign_storage_budget_refuses_hardware_admission_before_allocation() {
    let case = Case::alone("budget");
    configure(&case, &[]);
    assert_eq!(result(&case.run("exit", 0), 0)["class"], "completed");
    fill(&case, 100);
    let refused = case.run("exit", 0);
    assert_eq!(refused.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&refused.stderr).contains("artifact_inodes"));
    assert!(!case.dir(2).exists());
    let mut deep = case.state.join("deep");
    fs::create_dir(&deep).unwrap();
    for _ in 0..64 {
        deep = deep.join("n");
        fs::create_dir(&deep).unwrap();
    }
    let held = case.run("exit", 0);
    assert_eq!(held.status.code(), Some(4));
    assert!(!case.dir(2).exists());
    assert_eq!(case.report()["hardware"][0]["class"], "completed");
}

#[test]
fn campaign_storage_budget_charges_every_slot_for_hardware_admission() {
    let case = Case::alone("budget-slots");
    configure(&case, &[("slots", 2), ("artifact_inodes", 150)]);
    fill(&case, 50);
    let refused = case.run("exit", 0);
    assert_eq!(refused.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&refused.stderr).contains("artifact_inodes"));
    assert!(!case.dir(1).exists());
}

#[test]
fn a_lone_help_word_prints_the_usage_and_each_refusal_beside_it_stands() {
    let case = Case::new("help");
    let hardware = |words: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_campaign"))
            .arg("hardware")
            .args(words)
            .current_dir(&case.root)
            .output()
            .unwrap()
    };
    for words in [&["--help"][..], &["run", "--help"], &["dispose", "--help"]] {
        let output = hardware(words);
        let usage = String::from_utf8(output.stdout).unwrap();
        assert_eq!(output.status.code(), Some(0), "{words:?}");
        assert!(output.stderr.is_empty(), "{words:?}");
        assert!(
            usage.starts_with("usage: campaign hardware run --state DIR --profile NAME "),
            "{words:?}: {usage}"
        );
        assert!(
            usage.contains(
                "\n       campaign hardware dispose --state DIR --run N --evidence TEXT\n"
            ),
            "{words:?}: {usage}"
        );
        assert!(usage.ends_with("on the host.\n"), "{words:?}: {usage}");
    }
    for (words, line) in [
        (&[][..], "campaign hardware: expected hardware action\n"),
        (
            &["help"][..],
            "campaign hardware: expected run or dispose\n",
        ),
        (
            &["run", "--help", "--state"][..],
            "campaign hardware: unknown or repeated --help\n",
        ),
    ] {
        let output = hardware(words);
        assert_eq!(output.status.code(), Some(2), "{words:?}");
        assert!(output.stdout.is_empty(), "{words:?}");
        assert_eq!(String::from_utf8_lossy(&output.stderr), line, "{words:?}");
    }
    assert!(!case.state.join("hardware").exists());
}
