use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

const COMMANDS: [&str; 17] = [
    "admit",
    "calibrate",
    "collect",
    "configure",
    "confirm",
    "corpus",
    "dispatch",
    "dispose",
    "findings",
    "fuzz",
    "fuzz-status",
    "report",
    "show",
    "status",
    "sweep",
    "sweep-status",
    "triage",
];

const ROUTES: [&str; 5] = [
    "sim",
    "hardware",
    "hardware-gate",
    "gate",
    "admission-probe",
];

struct Fresh(PathBuf);

impl Fresh {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let number = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = Path::new(env!("CARGO_TARGET_TMPDIR"))
                .join(format!("words-{}-{number}", std::process::id()));
            match fs::DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => panic!("{}: {error}", path.display()),
            }
        }
    }
}

impl Drop for Fresh {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn campaign(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_campaign"))
        .args(args)
        .env_remove("CAMPAIGN_CGROUP_ROOT")
        .stdin(Stdio::null())
        .output()
        .expect("the binary starts")
}

fn printing_to(args: &[&str], stdout: impl Into<Stdio>) -> Output {
    Command::new(env!("CARGO_BIN_EXE_campaign"))
        .args(args)
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(Stdio::piped())
        .output()
        .expect("the binary starts")
}

fn text(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).expect("the binary prints UTF-8")
}

fn listed(list: &str) -> Vec<&str> {
    list.split(|c: char| c.is_whitespace() || c == ',')
        .filter(|word| COMMANDS.contains(word) || ROUTES.contains(word))
        .collect()
}

#[test]
fn the_command_list_answers_help_at_exit_0_and_no_command_at_exit_2() {
    let help = campaign(&["--help"]);
    assert_eq!(help.status.code(), Some(0));
    assert_eq!(text(&help.stderr), "");
    let list = text(&help.stdout);
    assert!(list.starts_with("usage: campaign <command> "), "{list}");
    let mut named = listed(list);
    named.sort_unstable();
    let mut expected: Vec<&str> = COMMANDS.into_iter().chain(ROUTES).collect();
    expected.sort_unstable();
    assert_eq!(named, expected, "{list}");

    let none = campaign(&[]);
    assert_eq!(none.status.code(), Some(2));
    assert_eq!(text(&none.stdout), "");
    assert_eq!(text(&none.stderr), list);

    let unknown = campaign(&["swep"]);
    assert_eq!(unknown.status.code(), Some(2));
    assert_eq!(text(&unknown.stdout), "");
    assert_eq!(
        text(&unknown.stderr),
        format!("campaign: no such command swep\n{list}")
    );
}

/// A command that needs a delegated cgroup and is given none names the
/// option and the variable that give one, and exits 2 ahead of its state.
/// A line that names neither fails each row.
#[test]
fn a_command_with_no_cgroup_root_names_the_option_and_the_variable() {
    let asset = "a".repeat(64);
    for (line, refusal) in [
        (
            vec!["dispatch", "--state", "/absent", "--archive", "/absent"],
            "campaign dispatch: dispatch requires a delegated cgroup root, from --cgroup-root or \
             CAMPAIGN_CGROUP_ROOT\n",
        ),
        (
            vec![
                "triage",
                "--state",
                "/absent",
                "--from-run",
                "run-1",
                "--step",
                "replay",
            ],
            "campaign triage: triage requires a delegated cgroup root, from --cgroup-root or \
             CAMPAIGN_CGROUP_ROOT\n",
        ),
        (
            vec![
                "corpus",
                "add",
                "--state",
                "/absent",
                "--archive",
                "/absent",
                "--bundle",
                "/absent",
                "--milestone",
                "m",
            ],
            "campaign corpus: corpus add requires a delegated cgroup root, from --cgroup-root or \
             CAMPAIGN_CGROUP_ROOT\n",
        ),
        (
            vec![
                "admit",
                "--state",
                "/absent",
                "--archive",
                "/absent",
                "--campaign",
                "c1",
                "--profile",
                "upload",
            ],
            "campaign admit: admission needs --cgroup-root or CAMPAIGN_CGROUP_ROOT\n",
        ),
    ] {
        let refused = campaign(&line);
        assert_eq!(refused.status.code(), Some(2), "{line:?}");
        assert_eq!(text(&refused.stdout), "", "{line:?}");
        assert_eq!(text(&refused.stderr), refusal, "{line:?}");
    }
    // `dispose` judges its evidence ahead of its state, so a placeholder is
    // named where the state path names no directory as well.
    let placed = campaign(&[
        "dispose",
        "--state",
        "/absent",
        "--finding",
        &asset,
        "--disposition",
        "resolved",
        "--evidence",
        "<TODO>",
    ]);
    assert_eq!(placed.status.code(), Some(2));
    assert!(
        text(&placed.stderr).starts_with("campaign dispose: --evidence holds the placeholder"),
        "{}",
        text(&placed.stderr)
    );
}

#[test]
fn a_state_path_with_no_directory_is_refused_and_nothing_is_made() {
    let scratch = Fresh::new();
    let asset = "a".repeat(64);
    let absent = scratch.0.join("no/such/state");
    let path = absent.to_str().expect("the scratch path is UTF-8");
    for (word, line) in [
        (
            "corpus",
            vec![
                "corpus",
                "add",
                "--archive",
                "/absent",
                "--bundle",
                "/absent",
                "--milestone",
                "m",
                "--cgroup-root",
                "/absent",
            ],
        ),
        ("corpus", vec!["corpus", "remove", "--asset", &asset]),
        (
            "triage",
            vec![
                "triage",
                "--from-run",
                "run-1",
                "--step",
                "replay",
                "--cgroup-root",
                "/absent",
            ],
        ),
        (
            "admit",
            vec![
                "admit",
                "--archive",
                "/absent",
                "--profile",
                "upload",
                "--campaign",
                "c1",
                "--cgroup-root",
                "/absent",
            ],
        ),
        (
            "calibrate",
            vec![
                "calibrate",
                "--archive",
                "/absent",
                "--profile",
                "upload",
                "--cgroup-root",
                "/absent",
            ],
        ),
        (
            "dispatch",
            vec![
                "dispatch",
                "--archive",
                "/absent",
                "--cgroup-root",
                "/absent",
            ],
        ),
        ("status", vec!["status"]),
        ("show", vec!["show"]),
        ("findings", vec!["findings"]),
        ("report", vec!["report"]),
        ("collect", vec!["collect"]),
        (
            "dispose",
            vec![
                "dispose",
                "--finding",
                "f-1",
                "--disposition",
                "resolved",
                "--evidence",
                "e",
            ],
        ),
    ] {
        let mut args = line.clone();
        args.extend(["--state", path]);
        let refused = campaign(&args);
        assert_eq!(refused.status.code(), Some(2), "{line:?}");
        assert_eq!(text(&refused.stdout), "", "{line:?}");
        assert_eq!(
            text(&refused.stderr),
            format!(
                "campaign {word}: --state {path} names no directory; `campaign configure` \
                 makes a state directory\n"
            )
        );
        assert_eq!(
            fs::read_dir(&scratch.0).expect("the scratch lists").count(),
            0,
            "{line:?}"
        );
    }

    let file = scratch.0.join("file");
    fs::write(&file, "kept").expect("the file is written");
    let at_file = file.to_str().expect("the scratch path is UTF-8");
    let refused = campaign(&["corpus", "remove", "--state", at_file, "--asset", &asset]);
    assert_eq!(
        text(&refused.stderr),
        format!(
            "campaign corpus: --state {at_file} names no directory; `campaign configure` makes \
             a state directory\n"
        )
    );
    assert_eq!(refused.status.code(), Some(2));
    assert_eq!(fs::read(&file).expect("the file reads"), b"kept");
    fs::remove_file(&file).expect("the file is removed");

    let unmarked = scratch.0.join("unmarked");
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&unmarked)
        .expect("the directory is made");
    let taken = campaign(&[
        "corpus",
        "remove",
        "--state",
        unmarked.to_str().expect("the scratch path is UTF-8"),
        "--asset",
        &asset,
    ]);
    assert_eq!(taken.status.code(), Some(2));
    assert_eq!(
        text(&taken.stderr),
        "campaign corpus: unknown corpus asset\n"
    );
    assert!(unmarked.join(".state").is_file());

    // `status`, `show`, `findings` and `report` open the directory their
    // path resolves to, so a link to a state is read as the state is, and
    // a link to nothing names no directory. A reading of the path that
    // takes the link itself for the entry refuses the first with the
    // second's line.
    let linked = scratch.0.join("linked");
    std::os::unix::fs::symlink(&unmarked, &linked).expect("the link is made");
    let dangling = scratch.0.join("dangling");
    std::os::unix::fs::symlink(scratch.0.join("gone"), &dangling).expect("the link is made");
    for word in ["status", "show", "findings", "report"] {
        let at = |path: &Path| campaign(&[word, "--state", path.to_str().expect("UTF-8")]);
        let (direct, through) = (at(&unmarked), at(&linked));
        assert_eq!(through.status.code(), direct.status.code(), "{word}");
        if word == "findings" {
            assert_eq!(through.status.code(), Some(0));
            assert_eq!(text(&through.stdout), text(&direct.stdout));
        }
        assert!(
            !text(&through.stderr).contains("names no directory"),
            "{word}"
        );
        let refused = at(&dangling);
        assert_eq!(refused.status.code(), Some(2), "{word}");
        assert_eq!(
            text(&refused.stderr),
            format!(
                "campaign {word}: --state {} names no directory; `campaign configure` makes a \
                 state directory\n",
                dangling.display()
            )
        );
    }
    fs::remove_file(&linked).expect("the link is removed");
    fs::remove_file(&dangling).expect("the link is removed");

    let mut configure = vec!["configure", "--state", path];
    let settings = [
        "slots=1",
        "reserve_slots=1",
        "cores=4",
        "memory=1024",
        "cpu=60",
        "tree_memory=128",
        "attempt_output=100",
        "attempt_inodes=10",
        "wall=60",
        "processes=64",
        "artifact_bytes=50000000",
        "artifact_inodes=100",
        "backlog=10",
        "retained_builds=1",
    ];
    for setting in settings {
        configure.extend(["--set", setting]);
    }
    let made = campaign(&configure);
    assert_eq!(made.status.code(), Some(0), "{}", text(&made.stderr));
    assert!(absent.join("config.json").is_file());
}

const SWEEP: &str = r#"{"build":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","campaign":"host","counts":{},"archive":"kept","profiles":{"upload":{"next":5,"runs":5,"pass":5,"uncredited":{},"suspects":0,"replays":0,"turns":0,"operations":0,"decisions":0,"faults_delivered":0,"active_us":0,"skipped_s":0,"skipped_us":0,"busy_us":0,"history":false}},"elapsed_ms":7000}"#;

fn swept(scratch: &Fresh) -> String {
    let root = scratch.0.join("root");
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&root)
        .expect("the root is made");
    fs::write(root.join("sweep.json"), SWEEP).expect("the totals are written");
    root.to_str().expect("the scratch path is UTF-8").to_owned()
}

fn lines(root: &str) -> Vec<Vec<&str>> {
    vec![
        vec!["--help"],
        vec!["show", "--help"],
        vec!["admit", "--help"],
        vec!["sweep-status", "--root", root],
        vec!["sweep-status", "--root", root, "--summary"],
    ]
}

#[test]
fn a_full_device_at_standard_output_is_told_and_exits_4() {
    let scratch = Fresh::new();
    let root = swept(&scratch);
    let whole = campaign(&["sweep-status", "--root", &root]);
    assert_eq!(whole.status.code(), Some(0), "{}", text(&whole.stderr));
    assert!(text(&whole.stdout).starts_with(r#"{"campaign":"host","#));
    for line in lines(&root) {
        let full = fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .expect("the full device opens");
        let ended = printing_to(&line, full);
        assert_eq!(
            text(&ended.stderr),
            "campaign: standard output: No space left on device (os error 28)\n",
            "{line:?}"
        );
        assert_eq!(ended.status.code(), Some(4), "{line:?}");
    }
}

#[test]
fn a_file_size_limit_at_standard_output_is_told_and_exits_4() {
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    let scratch = Fresh::new();
    let root = swept(&scratch);
    let limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    for (number, line) in lines(&root).into_iter().enumerate() {
        let printed = scratch.0.join(format!("printed-{number}"));
        let file = fs::File::create_new(&printed).expect("the output file is made");
        let mut command = Command::new(env!("CARGO_BIN_EXE_campaign"));
        command.args(&line).stdin(Stdio::null()).stdout(file);
        // SAFETY: the hook runs in the forked child ahead of its exec. The
        // closure owns `limit`, so its address stays valid through the
        // `setrlimit` call. The call takes no lock and allocates nothing,
        // and the hook builds its `io::Error` from `errno`, stored inline.
        unsafe {
            command.pre_exec(move || {
                if libc::setrlimit(libc::RLIMIT_FSIZE, &raw const limit) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let ended = command
            .stderr(Stdio::piped())
            .output()
            .expect("the binary starts");
        assert_eq!(ended.status.signal(), None, "{line:?}");
        assert_eq!(
            text(&ended.stderr),
            "campaign: standard output: File too large (os error 27)\n",
            "{line:?}"
        );
        assert_eq!(ended.status.code(), Some(4), "{line:?}");
        assert_eq!(fs::read(&printed).expect("the file reads"), b"", "{line:?}");
    }
}

#[test]
fn a_pipe_with_no_reader_at_standard_output_is_told_and_exits_4() {
    let scratch = Fresh::new();
    let root = swept(&scratch);
    for line in lines(&root) {
        let (reader, writer) = std::io::pipe().expect("a pipe opens");
        drop(reader);
        let ended = printing_to(&line, writer);
        assert_eq!(
            text(&ended.stderr),
            "campaign: standard output: Broken pipe (os error 32)\n",
            "{line:?}"
        );
        assert_eq!(ended.status.code(), Some(4), "{line:?}");
    }
}

#[test]
fn a_refusal_with_nothing_to_print_keeps_its_status_and_names_no_stream() {
    let scratch = Fresh::new();
    let root = scratch.0.to_str().expect("the scratch path is UTF-8");
    let full = fs::OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .expect("the full device opens");
    let ended = printing_to(&["sweep-status", "--root", root], full);
    assert_eq!(
        text(&ended.stderr),
        "campaign sweep-status: the root holds no sweep\n"
    );
    assert_eq!(ended.status.code(), Some(2));
}

#[test]
fn a_command_that_ends_nonzero_keeps_its_status_and_still_names_the_stream() {
    let scratch = Fresh::new();
    let artifacts = scratch.0.join("artifacts");
    let line = [
        "sim",
        "capabilities",
        "--archive",
        "/absent",
        "--artifacts",
        artifacts.to_str().expect("the scratch path is UTF-8"),
    ];
    let whole = campaign(&line);
    assert_eq!(whole.status.code(), Some(2));
    let printed: serde_json::Value = serde_json::from_slice(&whole.stdout).expect("a JSON line");
    assert_eq!(printed["class"], "rejected");
    let refusal = format!(
        "campaign sim: {}\n",
        printed["reason"].as_str().expect("a reason")
    );
    assert_eq!(text(&whole.stderr), refusal);
    let full = fs::OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .expect("the full device opens");
    let ended = printing_to(&line, full);
    assert_eq!(
        text(&ended.stderr),
        format!("{refusal}campaign: standard output: No space left on device (os error 28)\n")
    );
    assert_eq!(ended.status.code(), Some(2));
}

#[test]
fn each_command_prints_its_usage_for_help_alone_at_exit_0() {
    for command in COMMANDS {
        let help = campaign(&[command, "--help"]);
        assert_eq!(help.status.code(), Some(0), "{command}");
        assert_eq!(text(&help.stderr), "", "{command}");
        let usage = text(&help.stdout);
        assert!(
            usage.starts_with(&format!("usage: campaign {command} ")) && usage.ends_with('\n'),
            "{command}: {usage}"
        );
        let more = campaign(&[command, "--help", "--help"]);
        assert_eq!(more.status.code(), Some(2), "{command}");
        assert_eq!(text(&more.stdout), "", "{command}");
    }
    for (command, sentences) in [
        (
            "corpus",
            &[
                "campaign corpus add --state DIR --archive DIR --bundle FILE --milestone NAME",
                "campaign corpus remove --state DIR --asset DIGEST",
                "corpus_bytes",
                "frees one corpus_count slot",
                "four 1 MiB stream bounds",
            ][..],
        ),
        (
            "admit",
            &[
                "--target ASSET (--suffixes N [--siblings M] | --explore)",
                "[--set KEY=COUNT] [--watchdog SECONDS] [--cgroup-root DIR]",
                "corpus version current at admission",
            ],
        ),
        (
            "triage",
            &[
                "--from-run FINDING_ID --step replay|rerun|reduce [--archive DIR]",
                "explicit reduce may repeat",
            ],
        ),
    ] {
        let help = campaign(&[command, "--help"]);
        let usage = text(&help.stdout);
        for sentence in sentences {
            assert!(usage.contains(sentence), "{command}: {sentence}");
        }
    }
    for form in ["add", "remove"] {
        assert_eq!(
            campaign(&["corpus", form, "--help"]).stdout,
            campaign(&["corpus", "--help"]).stdout
        );
    }
    let named = |usage: &str| -> std::collections::BTreeSet<String> {
        usage
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
            .filter(|word| word.starts_with("--"))
            .map(str::to_owned)
            .collect()
    };
    for (command, keys) in [
        (
            "corpus",
            &[
                "--state",
                "--archive",
                "--bundle",
                "--milestone",
                "--cgroup-root",
                "--asset",
            ][..],
        ),
        (
            "admit",
            &[
                "--state",
                "--archive",
                "--campaign",
                "--profile",
                "--run",
                "--attempts",
                "--set",
                "--watchdog",
                "--cgroup-root",
                "--target",
                "--suffixes",
                "--siblings",
                "--explore",
            ],
        ),
        (
            "triage",
            &[
                "--state",
                "--from-run",
                "--step",
                "--archive",
                "--cgroup-root",
            ],
        ),
    ] {
        let help = campaign(&[command, "--help"]);
        assert_eq!(
            named(text(&help.stdout)),
            keys.iter().map(|key| (*key).to_owned()).collect(),
            "{command}"
        );
    }
    assert_eq!(
        text(&campaign(&["dispatch", "--help"]).stdout),
        "usage: campaign dispatch --state DIR --archive DIR --cgroup-root DIR --for SECONDS \
         --max-attempts N --poll SECONDS --kill-wait SECONDS\n"
    );
    assert_eq!(
        text(&campaign(&["sweep-status", "--help"]).stdout),
        "usage: campaign sweep-status --root DIR --summary\n"
    );
}

#[test]
fn a_standard_output_opened_for_reading_alone_is_told_and_exits_4() {
    let scratch = Fresh::new();
    let root = swept(&scratch);
    let held = scratch.0.join("held");
    fs::write(&held, "kept").expect("the file is written");
    for line in lines(&root) {
        let reading = fs::File::open(&held).expect("the file opens for reading");
        let ended = printing_to(&line, reading);
        assert_eq!(
            text(&ended.stderr),
            "campaign: standard output: Bad file descriptor (os error 9)\n",
            "{line:?}"
        );
        assert_eq!(ended.status.code(), Some(4), "{line:?}");
    }
    assert_eq!(fs::read(&held).expect("the file reads"), b"kept");
    let refused = printing_to(
        &["sweep-status", "--root", scratch.0.to_str().expect("UTF-8")],
        fs::File::open(&held).expect("the file opens for reading"),
    );
    assert_eq!(
        text(&refused.stderr),
        "campaign sweep-status: the root holds no sweep\n"
    );
    assert_eq!(refused.status.code(), Some(2));
}

#[test]
fn the_summary_prints_its_lines_and_one_closing_line_feed() {
    let scratch = Fresh::new();
    let root = swept(&scratch);
    let summary = campaign(&["sweep-status", "--root", &root, "--summary"]);
    assert_eq!(summary.status.code(), Some(0), "{}", text(&summary.stderr));
    assert_eq!(text(&summary.stderr), "");
    let printed = text(&summary.stdout);
    assert!(
        printed.starts_with(
            "root: campaign \"host\", counts none, 5 runs in 7 s, 0 replays\n\
             verdict keys: none\n\
             suspects: 0, 0 new, 0 under known rows\n"
        ),
        "{printed}"
    );
    assert!(
        printed.ends_with("not judged, the root records no rule catalog\n")
            && !printed.ends_with("\n\n"),
        "{printed}"
    );
}
