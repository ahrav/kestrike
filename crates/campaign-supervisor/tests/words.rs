#![cfg(all(target_os = "linux", target_pointer_width = "64"))]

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

struct Scratch(PathBuf);

impl Scratch {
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

impl Drop for Scratch {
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
        format!("campaign: no such command\n{list}")
    );
}

#[test]
fn a_state_path_with_no_directory_is_refused_and_nothing_is_made() {
    let scratch = Scratch::new();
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
