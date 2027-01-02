//! The word `replace` as a process: the built program's refusals, and whole orders over a made tree.
//!
//! The built program runs as root alone and asks `/usr/bin/systemctl`, so a case starts it for what it refuses and
//! for its `verdict`. Every whole order runs in a child of this test binary ([`child`]), which hands the library's
//! `replace` the same host as the program does, with a script in the service manager's place ([`MANAGER`]) and this
//! process's own user and group in the service's. A run as root over the service's own user is no case here.
//!
//! The executable that stands at the unit's path is a copy of the built program. A file that a case starts is one
//! `/bin/cp` made, since the kernel starts no file that is open for writing and a child that another case forks holds
//! a copy of each descriptor of this process until its exec.

use std::collections::BTreeSet;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::ExitStatusExt;

use kestrike_reconciler::attempt::Ruling;
use kestrike_reconciler::replace::{Begin, Order, Real, replace, told};

use super::*;

/// Names, for the child, the order that it runs: `upgrade`, `way-back`, or `resume` with a digest that it rules out.
const ORDER: &str = "KESTRIKE_RECONCILER_REPLACE";

/// A service manager of one unit, whose state is the files beside it: `state`, `run` with the count of runs, and
/// `loaded` with the unit file as it read it last. It notes its words in `asked`, and where `slow` stands a stop
/// waits for `go`.
const MANAGER: &str = r#"#!/bin/sh
d=${0%/*}
[ "$1" = show ] || echo "$*" >> "$d/asked"
case "$1" in
show)
  command=$(/usr/bin/sed -n 's/^ExecStart=//p' "$d/loaded")
  echo "ExecStart={ path=${command%% *} ; argv[]=$command ; ignore_errors=no ; start_time=[n/a] ; pid=0 }"
  for name in LimitCORE LimitCORESoft; do echo "$name=$(/usr/bin/sed -n 's/^LimitCORE=//p' "$d/loaded")"; done
  echo "ActiveState=$(/bin/cat "$d/state")"
  echo "FragmentPath=$d/unit"
  echo "UnitFileState=enabled"
  echo "Job="
  printf 'InvocationID=%032x\n' "$(/bin/cat "$d/run")"
  ;;
stop)
  while [ -e "$d/slow" ] && ! [ -e "$d/go" ]; do /bin/sleep 0.01; done
  echo inactive > "$d/state"
  ;;
start)
  echo $(($(/bin/cat "$d/run") + 1)) > "$d/run"
  echo active > "$d/state"
  ;;
daemon-reload) /bin/cp "$d/unit" "$d/loaded" ;;
*) exit 3 ;;
esac
"#;

/// A build that loads every configuration and prints the whole of it on both streams, as no build of this tree does.
const LOUD: &str = "#!/bin/sh\n[ \"$1 $2\" = 'verdict --config' ] || exit 9\n/bin/cat \"$3\"\n/bin/cat \"$3\" >&2\nexit 5\n";

/// A value of the configuration that no line of an order may show.
const SECRET: &str = "a-table-that-no-line-shows";

const HOLDS: &str = "holds kestrike-reconciler v1\n";

/// A file at `name` with `mode` that `/bin/cp` made of `from`.
fn copied(from: &Path, to: &Path, mode: u32) {
    let copy = Command::new("/bin/cp").arg(from).arg(to).status();
    assert!(copy.unwrap().success(), "the copy of {}", from.display());
    fs::set_permissions(to, fs::Permissions::from_mode(mode)).unwrap();
}

fn script(scratch: &Scratch, name: &str, text: &str) {
    let source = scratch.write(&format!("{name}.text"), text);
    copied(&source, &scratch.path().join(name), 0o755);
}

fn read(scratch: &Scratch, name: &str) -> String {
    fs::read_to_string(scratch.path().join(name)).unwrap()
}

/// The tree of an upgrade: the built program runs on a configuration of format 1, and the build that comes in is the
/// script `next`.
fn tree(name: &str, next: &str) -> Scratch {
    let scratch = Scratch::new(name);
    scratch.config(|config| {
        config["format"] = json!(1);
        config["table"] = json!(SECRET);
        config["replacement"] = json!({"size_gib": 7});
    });
    let config = scratch.path().join("config.json");
    fs::set_permissions(config, fs::Permissions::from_mode(0o644)).unwrap();
    let program = env!("CARGO_BIN_EXE_kestrike-reconciler").as_ref();
    copied(program, &scratch.path().join("build"), 0o755);
    script(&scratch, "manager", MANAGER);
    script(&scratch, "next-build", next);
    let unit = "[Service]\nExecStart=@DIR@/build run --config @DIR@/config.json\nLimitCORE=1\n";
    for (name, text) in [
        ("unit", &*format!("# that stands\n{unit}")),
        ("loaded", &*format!("# that stands\n{unit}")),
        ("next-unit", &*format!("# that comes in\n{unit}")),
        ("state", "active\n"),
        ("run", "1\n"),
        ("asked", ""),
        ("holds", HOLDS),
    ] {
        scratch.write(name, text);
    }
    fs::set_permissions(
        scratch.path().join("unit"),
        fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    scratch
}

/// Runs the order that [`ORDER`] names over the tree and exits with its status, as the program's word does.
#[test]
fn child() {
    let Some(tree) = child_of("replace::child") else {
        return;
    };
    let words = std::env::var(ORDER).unwrap();
    let (kind, ruled_out) = words.split_once(' ').unwrap_or((&words, ""));
    let begin = Begin {
        build: tree.join("next-build"),
        sha256: sha256sum(&tree.join("next-build")),
        unit: tree.join("next-unit"),
        outgoing: sha256sum(&tree.join("build")),
        former: (kind == "way-back").then(|| tree.join("former.json")),
        differs: BTreeSet::new(),
        tries: false,
    };
    let order = Order {
        attempt: tree.join("attempt"),
        lock: tree.join("holds"),
        ruled_out: (!ruled_out.is_empty()).then(|| Ruling {
            sha256: ruled_out.to_owned(),
            by: "entry 7".to_owned(),
        }),
        no_hold: Some(sha256sum(&tree.join("holds"))),
        begin: (kind != "resume").then_some(begin),
    };
    let own = fs::metadata(&tree).unwrap();
    let mut real = Real {
        manager: tree.join("manager").to_str().unwrap().to_owned(),
        service: (own.uid(), own.gid()),
    };
    running_file::refuses();
    std::process::exit(told(&replace(&order, &mut real)).into());
}

fn order(scratch: &Scratch, words: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "replace::child",
            "--exact",
            "--nocapture",
            "--test-threads",
            "1",
        ])
        .env(CHILD, scratch.path())
        .env(ORDER, words);
    command
}

/// What an order printed on both of its streams, with no value of the configuration in it.
fn printed(output: &Output) -> String {
    let text = String::from_utf8_lossy(&output.stdout).into_owned() + &stderr(output);
    assert!(!text.contains(SECRET), "{text}");
    text
}

/// The built program refuses `replace` with a command line that lacks a word, and it runs the word as root alone, each
/// at exit 2 with nothing on standard output. No file is made.
#[test]
fn the_built_program_refuses_a_short_command_line_and_every_user_but_root() {
    let scratch = tree("replace-refused", LOUD);
    let path = |name: &str| scratch.path().join(name).to_str().unwrap().to_owned();
    let digest = "0".repeat(64);
    let words = [
        "replace",
        "resume",
        "--attempt",
        &path("attempt"),
        "--lock",
        &path("holds"),
    ];
    let whole = [
        &words[..],
        &["--ruled-out", "none", "--no-hold-stands", &digest],
    ]
    .concat();
    let run = |words: &[&str]| binary(&words.iter().map(AsRef::as_ref).collect::<Vec<_>>());
    let short = run(&words);
    assert_eq!((short.status.code(), &*short.stdout), (Some(2), &b""[..]));
    let expected = "kestrike-reconciler: expected `upgrade`, `way-back` or `resume` after replace";
    assert!(stderr(&short).starts_with(expected), "{}", stderr(&short));
    assert!(stderr(&short).ends_with(init::USAGE), "{}", stderr(&short));
    if fs::metadata("/proc/self").unwrap().uid() == 0 {
        println!("not run: this process is root, over whose host the word would run");
        return;
    }
    let refused = run(&whole);
    assert_eq!(
        (refused.status.code(), &*refused.stdout),
        (Some(2), &b""[..])
    );
    let line = "kestrike-reconciler: refused: `replace` runs as root alone; no file that a unit reads was changed\n";
    assert_eq!(stderr(&refused), line);
    assert!(!scratch.path().join("attempt").exists());
}

/// An upgrade and its way back as processes. The `verdict` of each build that comes in prints the whole
/// configuration on both streams, which stands in the two private captures, while the order's own streams hold the
/// `verdict`'s status and none of its text. The service manager takes the stop, the reload and the start, in that
/// order and no more. The way back names the three files that the upgrade's attempt kept.
#[test]
fn an_upgrade_and_its_way_back_run_over_real_files_with_the_verdict_s_text_in_private_captures() {
    let scratch = tree("replace-both-ways", LOUD);
    let path = |name: &str| scratch.path().join(name);
    let stood = ["build", "config.json", "unit"].map(|name| sha256sum(&path(name)));
    let output = order(&scratch, "upgrade").output().unwrap();
    let text = printed(&output);
    assert_eq!(output.status.code(), Some(0), "{text}");
    assert!(text.contains("kestrike-reconciler: verdict 5\n"), "{text}");
    assert!(
        text.contains("configuration in of format 2, executable in, unit file in, unit up"),
        "{text}"
    );
    assert_eq!(
        read(&scratch, "asked"),
        "stop kestrike-reconciler\ndaemon-reload\nstart kestrike-reconciler\n"
    );
    let config: Value = serde_json::from_str(&read(&scratch, "config.json")).unwrap();
    assert_eq!(
        (&config["format"], config.get("replacement")),
        (&json!(2), None)
    );
    assert_eq!(sha256sum(&path("build")), sha256sum(&path("next-build")));
    for name in ["verdict.out", "verdict.err"] {
        let capture = path("attempt").join(name);
        assert!(
            fs::read_to_string(&capture).unwrap().contains(SECRET),
            "{name}"
        );
        assert_eq!(
            fs::metadata(&capture).unwrap().mode() & 0o777,
            0o600,
            "{name}"
        );
    }

    let kept = path("upgrade");
    fs::rename(path("attempt"), &kept).unwrap();
    fs::rename(kept.join("former.config"), path("former.json")).unwrap();
    // The build that goes back answers no `verdict` that loads here, so a script stands for it.
    script(&scratch, "next-build", &LOUD.replace("exit 5", "exit 0"));
    fs::write(path("next-unit"), read(&scratch, "upgrade/former.unit")).unwrap();
    let output = order(&scratch, "way-back").output().unwrap();
    let text = printed(&output);
    assert_eq!(output.status.code(), Some(0), "{text}");
    assert!(
        text.contains("configuration in of format 1, executable in, unit file in, unit up"),
        "{text}"
    );
    let went: Value = serde_json::from_str(&read(&scratch, "config.json")).unwrap();
    let former: Value = serde_json::from_str(&read(&scratch, "former.json")).unwrap();
    assert_eq!(went, former);
    assert_eq!(
        sha256sum(&kept.join("former.build")),
        stood[0],
        "the kept executable"
    );
    assert_eq!(sha256sum(&path("unit")), stood[2], "the kept unit file");
}

/// The built program is the build that comes in, and its loader refuses the configuration: a `tick_us` that is a
/// text. The order ends at exit 2 ahead of the head with the `verdict`'s status and the name of its capture, which
/// holds the loader's own line, and the unit, its files and the service manager were left alone.
#[test]
fn a_verdict_of_2_from_the_built_program_ends_the_order_ahead_of_the_stop() {
    let scratch = tree("replace-verdict", LOUD);
    let path = |name: &str| scratch.path().join(name);
    let mut config: Value = serde_json::from_str(&read(&scratch, "config.json")).unwrap();
    config["tick_us"] = json!(SECRET);
    fs::write(path("config.json"), config.to_string()).unwrap();
    let program = env!("CARGO_BIN_EXE_kestrike-reconciler");
    // One byte behind the program's image gives the copy a digest of its own and changes no instruction of it.
    fs::remove_file(path("next-build")).unwrap();
    let appended = format!("/bin/cp '{program}' \"$1\" && echo >> \"$1\" && /bin/chmod 755 \"$1\"");
    let made = Command::new("/bin/sh")
        .args(["-c", &appended, "sh"])
        .arg(path("next-build"))
        .status();
    assert!(made.unwrap().success());
    let stood = ["build", "config.json", "unit", "state", "run"].map(|name| sha256sum(&path(name)));
    let output = order(&scratch, "upgrade").output().unwrap();
    let text = printed(&output);
    assert_eq!(output.status.code(), Some(2), "{text}");
    let capture = path("attempt/verdict.err");
    assert!(
        text.contains(&format!("refused: {}: verdict 2;", capture.display())),
        "{text}"
    );
    let line = fs::read_to_string(&capture).unwrap();
    assert!(
        line.contains("configuration file: a value of the wrong type at line"),
        "{line}"
    );
    let stands =
        ["build", "config.json", "unit", "state", "run"].map(|name| sha256sum(&path(name)));
    assert_eq!(stands, stood);
    assert_eq!(read(&scratch, "asked"), "");
    assert!(!path("attempt/record").exists());
}

/// A `SIGKILL` during the stop ends the order with its lock, and the service manager ends the stop behind it.
/// While the first order waits, a second process meets the lock at exit 6. The `resume` goes forward from
/// `begun stop` and asks for no second stop.
#[test]
fn an_order_killed_in_its_stop_goes_on_behind_it_and_holds_the_lock_until_it_ends() {
    let scratch = tree("replace-killed", LOUD);
    let path = |name: &str| scratch.path().join(name);
    scratch.write("slow", "");
    let mut first = ServiceChild(
        order(&scratch, "upgrade")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let until = Instant::now() + Duration::from_secs(60);
    while read(&scratch, "asked").is_empty() {
        assert!(
            Instant::now() < until && first.running(),
            "the order reached no stop"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let second = order(&scratch, "resume").output().unwrap();
    assert_eq!(second.status.code(), Some(6), "{}", printed(&second));
    first.signal(libc::SIGKILL);
    assert_eq!(first.0.wait().unwrap().signal(), Some(libc::SIGKILL));
    scratch.write("go", "");
    while read(&scratch, "state") != "inactive\n" {
        assert!(Instant::now() < until, "the stop did not end");
        std::thread::sleep(Duration::from_millis(5));
    }
    let output = order(&scratch, "resume").output().unwrap();
    let text = printed(&output);
    assert_eq!(output.status.code(), Some(0), "{text}");
    let record = read(&scratch, "attempt/record");
    let begun = record
        .lines()
        .find(|line| line.starts_with("begun stop "))
        .unwrap();
    assert!(
        text.contains(&format!("kestrike-reconciler: behind `{begun}`: rename\n")),
        "{text}"
    );
    assert_eq!(
        read(&scratch, "asked"),
        "stop kestrike-reconciler\ndaemon-reload\nstart kestrike-reconciler\n"
    );
    assert_eq!(sha256sum(&path("build")), sha256sum(&path("next-build")));
}

/// Each standard output that refuses the report ends the call at exit 1 with one line that names the stream and how
/// the order ended. A `resume` of an ended order makes no act and prints the end again at exit 0. Once the incoming
/// build is ruled out, the same call ends at 14 over the run that stands.
#[test]
fn a_refused_report_ends_1_and_a_later_resume_prints_the_end_again() {
    let scratch = tree("replace-report", LOUD);
    let whole = order(&scratch, "upgrade").output().unwrap();
    assert_eq!(whole.status.code(), Some(0), "{}", printed(&whole));
    let asked = read(&scratch, "asked");
    for (name, _, error) in refusing() {
        let mut refused = order(&scratch, "resume");
        let refused = refused.env(running_file::REFUSING, name).output().unwrap();
        let text = printed(&refused);
        assert_eq!(refused.status.code(), Some(1), "{name}: {text}");
        let line = format!(
            "kestrike-reconciler: standard output: {error}; kestrike-reconciler: replaced:"
        );
        assert!(text.contains(&line), "{name}: {text}");
    }
    let again = order(&scratch, "resume").output().unwrap();
    assert_eq!(again.status.code(), Some(0), "{}", printed(&again));
    let digest = sha256sum(&scratch.path().join("next-build"));
    let ruled = order(&scratch, &format!("resume {digest}"))
        .output()
        .unwrap();
    assert_eq!(ruled.status.code(), Some(14), "{}", printed(&ruled));
    assert_eq!(
        read(&scratch, "asked"),
        asked,
        "neither call asked for an act"
    );
}
