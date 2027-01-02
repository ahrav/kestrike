use std::ffi::OsString;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::{collections::BTreeMap, fs, path::PathBuf};

use super::{MEASURE, evidence, trace};
use crate::fixtures::tests::script;
use crate::measurement_frame::tracked_tree::{commit, repository};
use crate::paths::tests::Scratch;

const END: &str = "+++ exited with 0 +++\n";
const ROOT: &str = "execve(\"/measure\", [\"/measure\", \"measure\"], 0x1 /* 3 vars */) = 0\n";

fn judge(tape: &str, extra: &str, inherited: bool, socket: bool) -> Result<(), String> {
    judge_from(ROOT, tape, extra, inherited, socket)
}

fn judge_from(
    root: &str,
    tape: &str,
    extra: &str,
    inherited: bool,
    socket: bool,
) -> Result<(), String> {
    let scratch = Scratch::new("measure-trace");
    let stops = traces_in(&scratch.0, root, tape, extra, [inherited, socket]);
    trace::judge(&scratch.0, &stops).map_err(|e| e.to_string())
}

/// `traces_in` writes the three traces of a run into `out` and returns the censuses of its two tools.
fn traces_in(
    out: &Path,
    root: &str,
    tape: &str,
    extra: &str,
    [inherited, socket]: [bool; 2],
) -> trace::Stops {
    fs::write(out.join("trace.100"), format!("{root}{extra}{END}")).unwrap();
    let tool = |verb: &str, action: &str| {
        format!(
            "execve(\"/proc/self/fd/3\", [\"/proc/self/fd/3\", \"/top\", \"{verb}\", \"{action}\", \"--flag\"], 0x1) = 0 (DELAYED)\n"
        )
    };
    fs::write(
        out.join("trace.200"),
        format!("{}{tape}", tool("measure-tape", "tape")),
    )
    .unwrap();
    fs::write(
        out.join("trace.300"),
        format!("{}{END}", tool("measure-judge", "samples")),
    )
    .unwrap();
    let census = |inherit, parent_socket| {
        let count = if inherit { 4 } else { 3 };
        let child = (0..count)
            .map(|fd| (fd, PathBuf::from("/dev/null")))
            .collect();
        let parent = if parent_socket {
            BTreeMap::from([(3, "socket:[12]".into())])
        } else {
            BTreeMap::new()
        };
        trace::Census { child, parent }
    };
    BTreeMap::from([
        (200, census(inherited, false)),
        (300, census(false, socket)),
    ])
}

#[test]
fn a_trace_file_of_a_noncanonical_or_unreadable_name_is_refused() {
    let tool = |verb: &str, action: &str| {
        format!(
            "execve(\"/proc/self/fd/3\", [\"/proc/self/fd/3\", \"/top\", \"{verb}\", \"{action}\", \"--flag\"], 0x1) = 0 (DELAYED)\n"
        )
    };
    let census = trace::Census {
        child: (0..3).map(|fd| (fd, PathBuf::from("/dev/null"))).collect(),
        parent: BTreeMap::new(),
    };
    let stops = BTreeMap::from([(200, census)]);
    for name in ["trace.0200", "trace.+200"] {
        let scratch = Scratch::new("measure-trace-names");
        fs::write(scratch.0.join("trace.100"), format!("{ROOT}{END}")).unwrap();
        let tape = format!("{}{END}", tool("measure-tape", "tape"));
        fs::write(scratch.0.join("trace.200"), tape).unwrap();
        let judged = format!("{}{END}", tool("measure-judge", "samples"));
        fs::write(scratch.0.join(name), judged).unwrap();
        let refused = trace::judge(&scratch.0, &stops).map_err(|e| e.to_string());
        assert!(
            refused
                .as_ref()
                .is_err_and(|why| why.contains("invalid or excess trace file")),
            "{name} reads as the census of 200 beside trace.200: {refused:?}"
        );
    }
    let scratch = Scratch::new("measure-trace-bytes");
    fs::write(scratch.0.join("trace.100"), format!("{ROOT}{END}")).unwrap();
    let unread = std::ffi::OsStr::from_bytes(b"trace.\xff");
    fs::write(scratch.0.join(unread), END).unwrap();
    let refused = trace::judge(&scratch.0, &BTreeMap::new()).map_err(|e| e.to_string());
    assert!(
        refused
            .as_ref()
            .is_err_and(|why| why.contains("invalid or excess trace file")),
        "a trace name that is no UTF-8: {refused:?}"
    );
}

#[test]
fn evidence_text_reads_a_regular_file_alone_and_follows_no_link() {
    let scratch = Scratch::new("measure-trace-text");
    let file = scratch.0.join("file");
    fs::write(&file, "bytes").unwrap();
    assert_eq!(
        evidence::text(&file).map_err(|e| e.to_string()),
        Ok("bytes".to_owned())
    );
    let link = scratch.0.join("link");
    std::os::unix::fs::symlink(&file, &link).unwrap();
    assert!(evidence::text(&link).is_err(), "a link to a regular file");
    let fifo = scratch.0.join("fifo");
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap();
    assert!(made.success());
    assert!(
        evidence::text(&fifo).is_err(),
        "a FIFO with no writer is refused without a wait"
    );
}

#[test]
fn a_complete_trace_keeps_only_standard_descriptors() {
    assert_eq!(judge(END, "", false, false), Ok(()));
    let started =
        "rseq(0xffff0000, 0x20, 0, 0xd428bc00) = 0\nset_robust_list(0xffff0100, 24) = 0\n";
    assert_eq!(judge(END, started, false, false), Ok(()));
    assert!(
        judge(END, "", true, false)
            .unwrap_err()
            .contains("descriptors")
    );
    assert!(
        judge(END, "", false, true)
            .unwrap_err()
            .contains("after attach")
    );
}

#[test]
fn two_tool_execs_in_one_trace_are_refused_over_their_one_census() {
    let tool = |verb: &str, action: &str| {
        format!(
            "execve(\"/proc/self/fd/3\", [\"/proc/self/fd/3\", \"/top\", \"{verb}\", \"{action}\", \"--flag\"], 0x1) = 0 (DELAYED)\n"
        )
    };
    let scratch = Scratch::new("measure-trace-shared");
    fs::write(scratch.0.join("trace.100"), format!("{ROOT}{END}")).unwrap();
    let both = [
        tool("measure-tape", "tape"),
        tool("measure-judge", "samples"),
        END.to_owned(),
    ];
    fs::write(scratch.0.join("trace.200"), both.concat()).unwrap();
    let census = trace::Census {
        child: (0..3).map(|fd| (fd, PathBuf::from("/dev/null"))).collect(),
        parent: BTreeMap::new(),
    };
    let stops = BTreeMap::from([(200, census)]);
    let refused = trace::judge(&scratch.0, &stops).map_err(|e| e.to_string());
    assert!(
        refused
            .as_ref()
            .is_err_and(|why| why.ends_with("trace.200\": two tool execs share one census")),
        "the census of 200 stands for its first tool exec alone: {refused:?}"
    );
}

#[test]
fn a_root_exec_whose_path_holds_an_escaped_argument_boundary_is_read_whole() {
    for path in [r#"/m\", [\"x"#, r#"/m\", ["#, r#"/m\\"#, r#"/m\\\", ["#] {
        let named = format!("execve(\"{path}\", [\"{path}\", \"{MEASURE}\"], 0x1) = 0\n");
        assert_eq!(judge_from(&named, END, "", false, false), Ok(()), "{path}");
    }
    let path = r#"/m\", [\"x"#;
    let other = format!("execve(\"{path}\", [\"/m\", \"{MEASURE}\"], 0x1) = 0\n");
    let inner = format!(
        "execve(\"/m\\\", [\\\"/m\\\\\\\", \\\"{MEASURE}\\\"], \", [\"/other\"], 0x1) = 0\n"
    );
    for root in [other, inner] {
        let judged = judge_from(&root, END, "", false, false).unwrap_err();
        assert!(judged.contains("unexpected exec"), "{root}: {judged}");
    }
}

#[test]
fn a_tool_exec_whose_top_ends_with_an_escaped_quote_is_recognized() {
    let tool = |verb: &str, action: &str| {
        format!(
            "execve(\"/proc/self/fd/3\", [\"/proc/self/fd/3\", \"/top\\\", \", \"{verb}\", \"{action}\", \"--flag\"], 0x1) = 0 (DELAYED)\n"
        )
    };
    let scratch = Scratch::new("measure-trace-top");
    fs::write(scratch.0.join("trace.100"), format!("{ROOT}{END}")).unwrap();
    for (pid, verb, action) in [
        (200, "measure-tape", "tape"),
        (300, "measure-judge", "samples"),
    ] {
        let trace = format!("{}{END}", tool(verb, action));
        fs::write(scratch.0.join(format!("trace.{pid}")), trace).unwrap();
    }
    let census = || trace::Census {
        child: (0..3).map(|fd| (fd, PathBuf::from("/dev/null"))).collect(),
        parent: BTreeMap::new(),
    };
    let stops = BTreeMap::from([(200, census()), (300, census())]);
    let judged = trace::judge(&scratch.0, &stops).map_err(|e| e.to_string());
    assert_eq!(judged, Ok(()));
}

#[test]
fn a_socket_attempt_or_extra_exec_or_incomplete_trace_is_refused() {
    let libtest = concat!(
        "execve(\"/test\", [\"/test\", \"--exact\", ",
        "\"storage::device::spdk::hardware_tests::cell::measure::measure\"], 0x1) = 0\n",
    );
    let longer = "execve(\"/measure\", [\"/measure\", \"measure\", \"x\"], 0x1) = 0\n";
    let other = "execve(\"/measure\", [\"/other\", \"measure\"], 0x1) = 0\n";
    let failed = "execve(\"/measure\", [\"/measure\", \"measure\"], 0x1) = -1 ENOENT\n";
    for root in [libtest, longer, other, failed] {
        let judged = judge_from(root, END, "", false, false).unwrap_err();
        assert!(judged.contains("unexpected exec"), "{root}: {judged}");
    }
    let named = format!("execve(\"/m\", [\"/m\", \"{MEASURE}\"], 0x1) = 0\n");
    assert_eq!(judge_from(&named, END, "", false, false), Ok(()));
    assert!(
        judge(
            END,
            "socket(AF_NETLINK, SOCK_DGRAM, NETLINK_KOBJECT_UEVENT) = 7\n",
            true,
            false
        )
        .unwrap_err()
        .contains("socket creation")
    );
    assert!(
        judge(
            &format!("socketpair(AF_UNIX, SOCK_STREAM, 0, []) = -1 EPERM\n{END}"),
            "",
            false,
            false
        )
        .unwrap_err()
        .contains("socket creation")
    );
    assert!(
        judge(
            END,
            "execve(\"/usr/bin/systemctl\", [\"systemctl\"], 0x1) = 0\n",
            false,
            false
        )
        .unwrap_err()
        .contains("unexpected exec")
    );
    assert!(
        judge("", "", false, false)
            .unwrap_err()
            .contains("successful end")
    );
}

#[test]
fn only_a_whole_record_of_the_expected_executables_credits_attach() {
    let id = identity();
    let whole = r#"RECORD {"commit":"commit","executable_sha256":"exe","tools_sha256":"tools","kernel_read":"ok","cut":null,"judge":null,"teardown":null,"release":null,"limit":null,"unstopped":null,"opens":[{"open":"cold","session":1}]}"#;
    evidence::record(whole, &id).unwrap();
    for bad in [
        whole.replace("\"exe\"", "\"other\""),
        whole.replace("\"cold\"", "\"refused\""),
        whole.replace("\"cut\":null,", ""),
        whole.replace("\"cut\":null", "\"cut\":null,\"cut\":null"),
        format!("{whole}\n{whole}"),
    ] {
        assert!(evidence::record(&bad, &id).is_err(), "{bad}");
    }
    for (member, held, other, expected) in [
        ("commit", "\"commit\"", "\"x\"", "\"commit\""),
        ("executable_sha256", "\"exe\"", "\"x\"", "\"exe\""),
        ("tools_sha256", "\"tools\"", "\"x\"", "\"tools\""),
        ("kernel_read", "\"ok\"", "\"x\"", "\"ok\""),
        ("cut", "null", "7", "null"),
        ("judge", "null", "7", "null"),
        ("teardown", "null", "7", "null"),
        ("release", "null", "7", "null"),
        ("limit", "null", "7", "null"),
        ("unstopped", "null", "7", "null"),
        (
            "opens",
            "[{\"open\":\"cold\",\"session\":1}]",
            "[]",
            "a list with a cold or warm open",
        ),
    ] {
        let bad = whole.replace(
            &format!("\"{member}\":{held}"),
            &format!("\"{member}\":{other}"),
        );
        let error = evidence::record(&bad, &id).unwrap_err().to_string();
        let named = format!("the RECORD's {member} reads {other}, not {expected}");
        assert!(error.starts_with(&named), "{bad}: {error}");
    }
}

#[test]
fn the_tracer_starts_the_measure_executable_with_the_one_word_measure() {
    let run = super::Run {
        checkout: "/checkout".into(),
        top: "/top".into(),
        exe: "/kind/measure-copy".into(),
        tools: "/tools".into(),
        out: "/out".into(),
        seconds: 90,
    };
    let command = trace::traced(&run);
    let words: Vec<&std::ffi::OsStr> = command.get_args().collect();
    let ahead: Vec<&std::ffi::OsStr> = ["--kill-after=10s", "90s"]
        .into_iter()
        .chain(trace::TRACER)
        .chain(["/out/trace", "--"])
        .map(std::ffi::OsStr::new)
        .collect();
    assert_eq!(command.get_program(), "/usr/bin/timeout");
    assert_eq!(words[..ahead.len()], ahead[..]);
    assert_eq!(
        words[ahead.len()..],
        ["/kind/measure-copy", MEASURE].map(std::ffi::OsStr::new),
        "the traced command is the executable and the one word that roots a trace"
    );
    assert_eq!(MEASURE, "measure");
    assert_eq!(command.get_current_dir(), Some(Path::new("/checkout")));
}

/// `CALL` holds the words that [`a_call_of_the_tool_role`] hands the tool, joined as a `PATH` is.
const CALL: &str = "KESTRIKE_MEASURE_TRACE_CALL_ROLE";

/// `called` sets `CALL` to run the tool as a probe, under variables that the tool reads from its own environment.
#[test]
fn a_call_of_the_tool_role() {
    if let Some(words) = std::env::var_os(CALL) {
        let words: Vec<OsString> = std::env::split_paths(&words).map(Into::into).collect();
        println!("\nEXIT {}", super::run(Path::new("/"), &words));
    }
}

/// `called` returns the standard error of a call that exits 1. The call's evidence directory is `evidence` in `room`, and its measure exits 3.
fn called(
    room: &Path,
    checkout: &Path,
    limit: Option<&str>,
    [seconds, commit]: [&str; 2],
) -> String {
    let exe = room.join("measure");
    script(&exe, "#!/bin/sh\nexit 3\n");
    let words = [checkout, &exe, &room.join("evidence"), Path::new(seconds)];
    let role = "tools::measure_trace::linux::tests::a_call_of_the_tool_role";
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", role, "--nocapture", "--test-threads=1"])
        .env(CALL, std::env::join_paths(words).unwrap())
        .env("KESTRIKE_CELL_TOP", checkout)
        .env("KESTRIKE_CELL_TOOLS", &exe)
        .env_remove(super::LIMIT)
        .envs(limit.map(|limit| (super::LIMIT, limit)))
        .env("KESTRIKE_CELL_COMMIT", commit);
    let output = crate::restart::bounded(command, std::time::Duration::from_secs(120));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let error = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(stdout.contains("\nEXIT 1\n"), "{stdout}\n{error}");
    error
}

#[test]
fn a_bound_below_the_owner_s_limit_and_300_seconds_is_refused_ahead_of_the_evidence_directory() {
    let scratch = Scratch::new("measure-trace-bound");
    let (checkout, evidence) = (scratch.0.join("checkout"), scratch.0.join("evidence"));
    fs::create_dir(&checkout).unwrap();
    for (limit, seconds, refusal) in [
        (Some("90"), "1", "here 390, and reads 1\n"),
        (Some("90"), "90", "here 390, and reads 90\n"),
        (Some("90"), "209", "here 390, and reads 209\n"),
        (Some("90"), "389", "here 390, and reads 389\n"),
        (None, "604800", "KESTRIKE_CELL_LIMIT_S is unset\n"),
        (Some("1m"), "604800", "reads \"1m\", no whole number"),
        (Some("90"), "390", ""),
    ] {
        let error = called(&scratch.0, &checkout, limit, [seconds, ""]);
        let (named, passes) = (error.contains(super::LIMIT), refusal.is_empty());
        assert!(named != passes && error.contains(refusal), "{error}");
        assert_eq!(evidence.exists(), passes, "{seconds} over {limit:?}");
    }
    let check =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../campaign-perf/bench/check/src/main.rs");
    let rule = |limit| format!("at or above {limit} plus {} seconds", super::SLACK_S);
    let check = fs::read_to_string(check).unwrap();
    assert!(check.contains(&rule("--limit-s")), "the check's usage");
    assert!(super::USAGE.contains(&rule(super::LIMIT)), "the tool's");
}

/// `run_in` makes the two trees and the evidence directory of a run in `room`.
fn run_in(room: &Path) -> super::Run {
    let [checkout, top, out] = ["checkout", "top", "out"].map(|name| room.join(name));
    for directory in [&checkout, &top, &out] {
        fs::create_dir(directory).unwrap();
    }
    super::Run {
        checkout,
        top,
        exe: "/measure".into(),
        tools: "/tools".into(),
        out,
        seconds: 390,
    }
}

fn identity() -> evidence::Identity {
    evidence::Identity {
        commit: "commit".into(),
        exe: "exe".into(),
        tools: "tools".into(),
    }
}

/// The last row's run still stands when the observer meets a trace file it refuses, so the tool's own signal ends it.
#[test]
fn a_run_that_a_signal_or_the_bound_ended_asks_for_a_reboot_ahead_of_the_changed_tree() {
    for (measure, reboot) in [
        ("kill -KILL $$", true),
        ("exit 124", true),
        ("exit 137", true),
        ("exit 1", false),
        ("exit 127", false),
        ("exec sleep 600", true),
    ] {
        let scratch = Scratch::new("measure-trace-ended");
        let run = run_in(&scratch.0);
        if measure.contains("sleep") {
            fs::write(run.out.join("trace.x"), "").unwrap();
        }
        let mut child = Command::new("/bin/sh")
            .args(["-c", measure])
            .process_group(0)
            .spawn()
            .unwrap();
        let ran = trace::observe(&run, &mut child);
        let read = [String::new(), String::new()];
        let error = run.close(&identity(), &read, ran).unwrap_err().to_string();
        let asked = error.find("reboot the host");
        assert_eq!(asked.is_some(), reboot, "{measure}: {error}");
        let changed = error.find(" changed");
        assert!(changed.is_some() && asked < changed, "{measure}: {error}");
    }
}

#[test]
fn a_build_below_target_leaves_a_tree_s_digest_and_a_changed_source_does_not() {
    let scratch = Scratch::new("measure-trace-tree");
    for directory in ["target", "src/target"] {
        fs::create_dir_all(scratch.0.join(directory)).unwrap();
    }
    let after = |file: &str, text: &str| {
        fs::write(scratch.0.join(file), text).unwrap();
        evidence::tree(&scratch.0).unwrap()
    };
    after("target/built", "one");
    let first = after("src/target/file", "one");
    assert_eq!(after("target/built", "two"), first, "a build's file");
    assert_ne!(after("src/target/file", "two"), first, "a source's file");
}

#[test]
fn a_changed_tree_is_named_with_both_digests_and_a_failed_second_read_keeps_the_run_s_error() {
    let scratch = Scratch::new("measure-trace-changed");
    let run = run_in(&scratch.0);
    let [checkout, top] = evidence::trees(&run).unwrap();
    fs::write(run.top.join("file"), "more").unwrap();
    let changed = evidence::tree(&run.top).unwrap();
    let read = [checkout, top.clone()];
    let close = |ran| run.close(&identity(), &read, ran).unwrap_err().to_string();
    let error = close(Ok(BTreeMap::new()));
    let named = format!(
        "the source tree {:?} changed: before.sha256 holds {top}, after.sha256 {changed}, and no digest of a single file is taken",
        run.top
    );
    assert_eq!(error, named);
    fs::remove_dir_all(&run.top).unwrap();
    let error = close(Err("the run's own error".into()));
    assert!(error.starts_with("the run's own error\n"), "{error}");
    assert!(error.contains("tar of "), "{error}");
}

#[test]
fn a_commit_word_that_is_not_the_head_is_refused_ahead_of_the_run() {
    let scratch = Scratch::new("measure-trace-word");
    let checkout = repository("measure-trace-head", &[("file", b"text")]);
    let head = commit(&checkout.0, "head");
    let error = called(&scratch.0, &checkout.0, Some("90"), ["390", "other"]);
    for word in ["KESTRIKE_CELL_COMMIT", "\"other\"", &head] {
        assert!(error.contains(word), "{word}: {error}");
    }
    let evidence = scratch.0.join("evidence");
    assert!(evidence.is_dir() && !evidence.join("exit").exists());
}

#[test]
fn a_refused_record_leaves_the_trace_judged() {
    let opened = "socket(AF_UNIX, SOCK_STREAM, 0) = 7\n";
    for (extra, judged) in [
        ("", "the trace itself passed its judgment"),
        (opened, "observed socket creation attempt; see socket-calls"),
    ] {
        let scratch = Scratch::new("measure-trace-both");
        let run = run_in(&scratch.0);
        let read = evidence::trees(&run).unwrap();
        fs::write(run.out.join("stdout"), "RECORD {\"commit\":\"x\"}\n").unwrap();
        let stops = traces_in(&run.out, ROOT, END, extra, [false, false]);
        let error = run.close(&identity(), &read, Ok(stops)).unwrap_err();
        let both =
            format!("the RECORD's commit reads \"x\", not \"commit\"\nmeasure-trace: {judged}");
        assert_eq!(error.to_string(), both);
    }
}

#[test]
fn git_s_advice_on_an_owner_gives_way_to_the_one_this_tool_s_git_reads() {
    let scratch = Scratch::new("measure-trace-owner");
    let git = scratch.0.join("git");
    script(
        &git,
        "#!/bin/sh\necho \"fatal: detected dubious ownership in repository at '/c'\nTo add an exception for this directory, call:\n\n\tgit config --global --add safe.directory /c\" >&2\nexit 128\n",
    );
    let error = evidence::head(&git, &scratch.0, handed(&scratch.0, "4242")).unwrap_err();
    let error = error.to_string();
    assert!(
        error.contains("dubious ownership in repository at '/c'"),
        "{error}"
    );
    assert!(
        error.lines().last().unwrap().contains("SUDO_UID"),
        "{error}"
    );
    assert!(!error.contains("safe.directory"), "{error}");
}

fn handed(other: &Path, sudo_uid: &str) -> Vec<(OsString, OsString)> {
    vec![
        ("GIT_DIR".into(), other.join(".git").into()),
        ("GIT_WORK_TREE".into(), other.into()),
        ("HOME".into(), other.into()),
        ("SUDO_UID".into(), sudo_uid.into()),
    ]
}

#[test]
fn the_head_is_the_selected_checkout_s_under_another_repository_s_git_dir() {
    let selected = repository("measure-trace-selected", &[("file", b"selected")]);
    let head = commit(&selected.0, "selected");
    let other = repository("measure-trace-other", &[("file", b"other")]);
    assert_ne!(commit(&other.0, "other"), head);
    let found = evidence::head(
        Path::new("/usr/bin/git"),
        &selected.0,
        handed(&other.0, "4242"),
    );
    assert_eq!(found.map_err(|error| error.to_string()), Ok(head));
}

#[test]
fn a_refusing_git_gets_sudo_uid_alone_and_its_standard_error_ends_the_error_within_the_bound() {
    let scratch = Scratch::new("measure-trace-git");
    let git = scratch.0.join("git");
    script(
        &git,
        r#"#!/bin/sh
if [ "${SUDO_UID-}" = flood ]; then printf '%02000d' 0 >&2; exit 128; fi
echo "owner ${SUDO_UID-unset} dir ${GIT_DIR-unset} tree ${GIT_WORK_TREE-unset} home ${HOME-unset}" >&2
exit 128
"#,
    );
    let refused = |sudo_uid: &str| {
        evidence::head(&git, &scratch.0, handed(&scratch.0, sudo_uid))
            .unwrap_err()
            .to_string()
    };
    assert_eq!(
        refused("4242"),
        "git rev-parse: exit status: 128: owner 4242 dir unset tree unset home unset"
    );
    assert_eq!(
        refused("flood"),
        format!("git rev-parse: exit status: 128: {}", "0".repeat(1024))
    );
}

#[test]
fn a_host_class_and_a_boot_id_are_read_whole_or_refused() {
    let scratch = Scratch::new("measure-trace-host");
    let file = scratch.0.join("read");
    let read = |text: &str, reader: fn(&Path) -> Result<String, super::Fault>| {
        fs::write(&file, text).unwrap();
        reader(&file).map_err(|error| error.to_string())
    };
    let class = |text: &str| read(text, evidence::host_class);
    assert_eq!(class("r8gb.4xlarge\n"), Ok("r8gb.4xlarge".to_owned()));
    assert_eq!(class("HVM domU\n"), Ok("HVM domU".to_owned()));
    for refused in [
        "",
        "\n",
        "r8gb.4xlarge",
        "r8gb\n4xlarge\n",
        "r8gb\t4xlarge\n",
    ] {
        assert!(class(refused).is_err(), "{refused:?}");
    }
    assert!(class(&format!("{}\n", "m".repeat(65))).is_err());
    assert!(
        class(&"m".repeat(300))
            .unwrap_err()
            .contains("exceeds 256 bytes")
    );
    let boot = |text: &str| read(text, evidence::boot_id);
    let id = "a8283d9b-f3ed-4b74-80d3-5cd0d250e916";
    assert_eq!(boot(&format!("{id}\n")), Ok(id.to_owned()));
    for refused in [
        id.to_owned(),
        format!("{}\n", id.to_uppercase()),
        format!("{}\n", id.replace('-', "")),
        format!("{}0\n", id),
        format!("{}\n", id.replacen('a', "g", 1)),
        format!("{id}\n\n"),
    ] {
        assert!(boot(&refused).is_err(), "{refused:?}");
    }
    fs::remove_file(&file).unwrap();
    assert!(evidence::host_class(&file).is_err(), "a missing file");
}

/// Setting `ROLE` to any value enables the probe in [`a_started_thread_s_switches_role`].
const ROLE: &str = "KESTRIKE_MEASURE_TRACE_THREAD_ROLE";

const CALLS: u64 = 2_000;

/// `switches_under` sets `ROLE` to run this test as a probe and reads `SWITCHES <rise>` from stdout.
#[test]
fn a_started_thread_s_switches_role() {
    if std::env::var_os(ROLE).is_none() {
        return;
    }
    let switches = || {
        let status = fs::read_to_string("/proc/thread-self/status").unwrap();
        let line = status
            .lines()
            .find_map(|line| line.strip_prefix("voluntary_ctxt_switches:"));
        line.unwrap().trim().parse::<u64>().unwrap()
    };
    let rise = std::thread::spawn(move || {
        let before = switches();
        for _ in 0..CALLS {
            // SAFETY: `getppid` takes no arguments and reads no memory of this process.
            unsafe { libc::syscall(libc::SYS_getppid) };
        }
        switches() - before
    });
    println!("\nSWITCHES {}", rise.join().unwrap());
}

/// `tracer` uses the `trace::TRACER` layout: the program first, then its options. The result counts the voluntary context switches of the probe's thread.
fn switches_under(tracer: &[&str]) -> u64 {
    let scratch = Scratch::new("measure-trace-threads");
    let role = "tools::measure_trace::linux::tests::a_started_thread_s_switches_role";
    let mut command = std::process::Command::new(tracer[0]);
    command
        .args(&tracer[1..])
        .arg(scratch.0.join("trace"))
        .arg("--")
        .arg(std::env::current_exe().expect("the test executable resolves"))
        .args(["--exact", role, "--nocapture", "--test-threads=1"])
        .env(ROLE, "1")
        .stdin(std::process::Stdio::null());
    let output = crate::restart::bounded(command, std::time::Duration::from_secs(120));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "the traced role ended {}\n{stdout}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    let printed = stdout
        .lines()
        .find_map(|line| line.strip_prefix("SWITCHES "));
    printed
        .and_then(|rise| rise.parse().ok())
        .unwrap_or_else(|| panic!("the role printed no rise\n{stdout}"))
}

/// Each ptrace stop contributes a voluntary context switch to the probe thread's count. With the tool's tracer, the count increases by fewer than `CALLS / 10`. With `rseq` and `set_robust_list` removed from the trace set, the probe records at least `2 * CALLS` switches: one stop at entry and one at exit for each `getppid` call.
#[test]
#[ignore = "needs /usr/bin/strace with --seccomp-bpf and --kill-on-exit"]
fn a_thread_the_traced_case_starts_makes_its_calls_with_no_tracer_stop() {
    let program = trace::TRACER[0];
    if let Err(error) = fs::metadata(program) {
        panic!("the case needs the tracer {program}: {error}");
    }
    let traced = trace::TRACER
        .iter()
        .position(|option| option.starts_with("trace="))
        .expect("the tracer names its trace set");
    let mut narrow = trace::TRACER;
    narrow[traced] = "trace=socket,socketpair,execve,execveat,close_range";
    let stopped = switches_under(&narrow);
    assert!(
        stopped >= 2 * CALLS,
        "premise: the probe reads the stops, rise {stopped}"
    );
    let rise = switches_under(&trace::TRACER);
    assert!(
        rise < CALLS / 10,
        "the tool's tracer stopped the thread: rise {rise}"
    );
}
