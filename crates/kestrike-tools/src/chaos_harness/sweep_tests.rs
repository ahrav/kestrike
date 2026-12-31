use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs::{self, File};
use std::os::unix::fs::PermissionsExt as _;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::*;
use crate::chaos_harness::settings::Judged;
use crate::fixtures::tests::script;
use crate::paths::tests::Scratch;
use crate::process::Interrupt;

const CAMPAIGN: &str = r#"#!/bin/sh
name=$1; [ "$name" = sim ] && name=listing
echo "$*" >> "$STAND/args.$name"
for word in "$@"; do echo "$word"; done > "$STAND/words.$name"
echo "$0|${CAMPAIGN_CGROUP_ROOT-unset}|${KEPT-unset}" > "$STAND/self.$name"
[ -f "$STAND/act.$name" ] && . "$STAND/act.$name"
[ -f "$STAND/out.$name" ] && /usr/bin/cat "$STAND/out.$name"
exit "$(/usr/bin/cat "$STAND/exit.$name" 2>/dev/null || echo 0)"
"#;

const LISTING: &str = r#"{"capabilities": "profile: upload class=live\nprofile: k9 class=control\nfails: k9 violation 7 the rule\n"}"#;
const STATUS: &str = r#"{"campaign": "run-1", "elapsed_s": 120.5, "runs_per_s": 3.5,
  "profiles": {"upload": {"next": 40, "busy_us": 9, "pass": 40}, "k9": {"next": 7}}}"#;
const GROUP: &str =
    r#"group() { /usr/bin/mkdir -p "$1"; echo "$2" > "$1/cgroup.procs"; : > "$1/cgroup.kill"; }"#;

fn alone(name: &str) -> bool {
    crate::chaos_harness::tests::alone(module_path!(), name)
}

struct Bench {
    scratch: Scratch,
    plan: Plan,
    cgroup: Root,
}

impl Bench {
    fn new(defect: &str) -> Self {
        let scratch = Scratch::new("chaos-harness-sweep");
        let at = |name: &str| scratch.0.join(name);
        for directory in [
            "stand",
            "archive",
            "roots",
            "roots/run-1.harness",
            "out",
            "cgroup",
        ] {
            fs::create_dir(at(directory)).expect("the directory is new");
        }
        script(&at("campaign"), CAMPAIGN);
        fs::write(at("archive/build"), b"the build\n").expect("the build record");
        fs::write(at("cgroup/cgroup.procs"), b"").expect("the root's procs");
        let mut counts = Object::new();
        counts.insert("restarts", Value::Integer(Integer::from(3_u64)));
        counts.insert("faults", Value::Integer(Integer::from(0_u64)));
        let settings = Settings {
            scenario: "ks-upload".to_owned(),
            profiles: vec!["upload".to_owned(), "upload".to_owned()],
            counts,
            workers: Integer::from(28_u64),
            batch_s: Integer::from(30_u64),
            for_s: Integer::from(120_u64),
            deadline_s: Integer::from(3600_u64),
            rows: vec![Judged {
                id: "ks-upload".to_owned(),
                row: Object::new(),
                tool: "chaos-judge-validity".to_owned(),
            }],
        };
        let plan = Plan {
            run_id: "run-1".to_owned(),
            defect: defect.to_owned(),
            settings,
            archive: at("archive"),
            campaign: at("campaign"),
            root: at("roots/run-1"),
            scratch: at("roots/run-1.harness"),
            out: at("out"),
            system_build: sha256(&at("archive/build")).expect("the build's digest"),
            binary: sha256(&at("campaign")).expect("the binary's digest"),
        };
        let handle = File::open(at("cgroup")).expect("the cgroup root");
        let cgroup = Root::admitted(handle, at("cgroup")).expect("the root is admitted");
        let bench = Self {
            scratch,
            plan,
            cgroup,
        };
        bench.set("out.listing", LISTING);
        bench.set("out.sweep-status", STATUS);
        bench.set(
            "out.confirm",
            r#"{"dispatch": "queue_empty", "elapsed_s": 2}"#,
        );
        bench.set(
            "out.findings",
            r#"{"findings": [{"id": 1, "elapsed_s": 3}], "busy_us": 4}"#,
        );
        let made = r#"group "$CGROUP/sweep" ""; group "$CGROUP/sweep/pen-1" "11 12"
/usr/bin/mkdir "$ROOT"; echo '{"build": "root build"}' > "$ROOT/sweep.json"
/usr/bin/printf '%s\n' '{"key": "k", "elapsed_s": 1, "b": {"runs_per_s": 2, "a": 1}}' 'not json' '{"cut":' > "$ROOT/suspects.jsonl"
/usr/bin/printf '{"last": 1}' >> "$ROOT/suspects.jsonl""#;
        bench.set("act.sweep", &format!("{GROUP}\n{made}"));
        bench.set(
            "act.confirm",
            &format!("{GROUP}\ngroup \"$CGROUP/attempt-1\" \"21\""),
        );
        bench
    }

    fn at(&self, name: &str) -> PathBuf {
        self.scratch.0.join(name)
    }

    fn set(&self, name: &str, text: &str) {
        fs::write(self.at("stand").join(name), text).expect("the stand-in's control file");
    }

    fn file(&self, name: &str) -> String {
        fs::read_to_string(self.at(name)).unwrap_or_else(|_| String::from("<absent>"))
    }

    fn killed(&self, group: &str) -> bool {
        self.file(&format!("cgroup/{group}/cgroup.kill")) == "1"
    }

    fn environ(&self) -> Environ {
        let variable = |name: &str, path: PathBuf| (OsString::from(name), path.into_os_string());
        vec![
            variable("STAND", self.at("stand")),
            variable("CGROUP", self.at("cgroup")),
            variable("ROOT", self.plan.root.clone()),
            variable("CAMPAIGN_CGROUP_ROOT", self.at("another-root")),
        ]
    }

    fn sweep(&self, interrupt: &Interrupt) -> (Result<bool, Fault>, Swept) {
        let mut stopper = Stopper::new(interrupt, &self.plan.settings.deadline_s);
        let stale = Swept {
            findings_exit: Some(77),
            cause: Some(Text::from("an earlier run's")),
            commands: vec![("earlier", Vec::new())],
            ..Swept::default()
        };
        let (mut counted, mut swept) = (BTreeSet::new(), stale);
        let environ = self.environ();
        let mut sweep = Sweep {
            plan: &self.plan,
            stopper: &mut stopper,
            environ: &environ,
            cgroup: &self.cgroup,
            counted: &mut counted,
            places: &[],
        };
        let complete = sweep.run(&mut swept);
        (complete, swept)
    }

    fn swept(&self) -> (bool, Swept) {
        let (complete, swept) = self.sweep(&Interrupt::new());
        (complete.expect("no fault stops the run"), swept)
    }
}

fn exits(swept: &Swept) -> [Option<i32>; 5] {
    [
        swept.listing_exit,
        swept.sweep_exit,
        swept.status_exit,
        swept.confirm_exit,
        swept.findings_exit,
    ]
}

#[test]
fn a_sweep_that_returns_0_writes_every_copy_and_counts_and_kills_what_its_commands_left() {
    if !alone(
        "a_sweep_that_returns_0_writes_every_copy_and_counts_and_kills_what_its_commands_left",
    ) {
        return;
    }
    let bench = Bench::new("");
    let held = r#"[ "$(/usr/bin/cat "$CGROUP/$GROUP/cgroup.kill")" = 1 ] || exit 9"#;
    bench.set("act.sweep-status", &format!("GROUP=sweep/pen-1\n{held}"));
    bench.set("act.findings", &format!("GROUP=attempt-1\n{held}"));
    let (complete, swept) = bench.swept();
    assert!(complete);
    assert_eq!(
        exits(&swept),
        [Some(0); 5],
        "each command starts behind the kill of the groups the one before it made"
    );
    assert_eq!(swept.profiles, ["upload", "upload"]);
    assert_eq!(
        swept.left_a_process,
        Some(3),
        "two in the worker group and one in the attempt"
    );
    assert!(bench.killed("sweep/pen-1") && bench.killed("attempt-1") && !bench.killed("sweep"));
    assert_eq!(swept.cause, None);
    assert_eq!(
        swept.root_build,
        Some(Value::String(Text::from("root build")))
    );
    assert!(swept.archive_verified);
    assert_eq!(
        swept.archive_build_after.as_deref(),
        Some(bench.plan.system_build.as_str())
    );
    assert_eq!(swept.sweep_elapsed_s, Some(Value::Float(120.5)));
    assert_eq!(
        swept.confirm_dispatch,
        Some(Value::String(Text::from("queue_empty")))
    );
    assert_eq!(swept.status_refusal, None);
    let names: Vec<&str> = swept.commands.iter().map(|(name, _)| *name).collect();
    assert_eq!(
        names,
        ["listing", "sweep", "sweep-status", "confirm", "findings"]
    );
    let staged = bench.at("roots/run-1.harness/campaign");
    assert!(
        swept
            .commands
            .iter()
            .all(|(_, argv)| argv[0] == staged.as_os_str())
    );
    let (archive, root) = (bench.at("archive"), bench.at("roots/run-1"));
    let harness = bench.at("roots/run-1.harness");
    let cgroup = bench.at("cgroup");
    for name in names {
        assert_eq!(
            bench.file(&format!("stand/self.{name}")),
            format!("{}|{}|unset\n", staged.display(), cgroup.display()),
            "{name} runs from the staged copy with the admitted cgroup root and the given variables"
        );
    }
    let listing = fs::metadata(harness.join("listing")).expect("the listing's directory");
    assert!(listing.is_dir());
    assert_eq!(listing.permissions().mode() & 0o777, 0o700);
    assert_eq!(
        bench.file("stand/words.listing"),
        format!(
            "sim\ncapabilities\n--archive\n{}\n--artifacts\n{}/listing\n",
            archive.display(),
            harness.display()
        )
    );
    assert_eq!(
        bench.file("stand/words.sweep"),
        format!(
            "sweep\n--root\n{}\n--archive\n{}\n--campaign\nrun-1\n--profiles\nupload,upload\n\
             --workers\n28\n--batch\n30\n--for\n120\n--set\nrestarts=3\n--set\nfaults=0\n",
            root.display(),
            archive.display()
        )
    );
    assert_eq!(
        bench.file("stand/args.listing"),
        format!(
            "sim capabilities --archive {} --artifacts {}/listing\n",
            archive.display(),
            harness.display()
        )
    );
    assert_eq!(
        bench.file("stand/args.sweep"),
        format!(
            "sweep --root {} --archive {} --campaign run-1 --profiles upload,upload --workers 28 \
             --batch 30 --for 120 --set restarts=3 --set faults=0\n",
            root.display(),
            archive.display()
        )
    );
    assert_eq!(
        bench.file("stand/args.sweep-status"),
        format!("sweep-status --root {}\n", root.display())
    );
    assert_eq!(
        bench.file("stand/args.confirm"),
        format!(
            "confirm --root {} --archive {}\n",
            root.display(),
            archive.display()
        )
    );
    assert_eq!(
        bench.file("stand/args.findings"),
        format!("findings --state {}/confirm/state\n", root.display())
    );
    assert_eq!(
        bench.file("out/sweep-status.json"),
        "{\n \"campaign\": \"run-1\",\n \"profiles\": {\n  \"k9\": {\n   \"next\": 7\n  },\n  \
         \"upload\": {\n   \"next\": 40,\n   \"pass\": 40\n  }\n }\n}\n"
    );
    assert_eq!(
        bench.file("out/suspects.jsonl"),
        "{\"b\": {\"a\": 1}, \"key\": \"k\"}\nnot json\n{\"cut\":\n"
    );
    let build = &bench.plan.system_build;
    assert_eq!(
        bench.file("out/history.jsonl"),
        format!(
            "{{\"build\": \"{build}\", \"campaign\": \"run-1\", \"counts\": {{\"faults\": 0, \
             \"restarts\": 3}}, \"profile\": \"upload\", \"runs\": {{\"first\": 0, \"next\": 40}}}}\n"
        )
    );
    assert_eq!(
        bench.file("out/findings.json"),
        "{\n \"findings\": [\n  {\n   \"id\": 1\n  }\n ]\n}\n"
    );
    assert_eq!(bench.file("out/sweep-refusal.txt"), "<absent>");
    let range = crate::json::parse(r#"{"first": 0, "next": 40}"#).expect("JSON");
    assert_eq!(swept.runs, [("upload".to_owned(), range)]);
    assert_eq!(
        swept.listing.len(),
        1,
        "a profile the row lists twice is listed once"
    );
}

#[test]
fn a_control_sweeps_its_defect_where_the_worker_lists_it_as_a_profile() {
    if !alone("a_control_sweeps_its_defect_where_the_worker_lists_it_as_a_profile") {
        return;
    }
    let bench = Bench::new("k9");
    let (complete, swept) = bench.swept();
    assert!(complete);
    assert_eq!(swept.profiles, ["upload", "upload", "k9"]);
    assert!(
        bench
            .file("stand/args.sweep")
            .contains(" --profiles upload,upload,k9 ")
    );
    let k9 = swept.listing[1].1.as_ref().expect("the listed defect");
    assert_eq!(swept.listing[1].0, "k9");
    assert_eq!(
        k9.fails.as_ref().map(ToString::to_string).as_deref(),
        Some("violation 7 the rule")
    );
    let build = &bench.plan.system_build;
    let history = bench.file("out/history.jsonl");
    assert_eq!(
        history.lines().nth(1),
        Some(
            format!(
                "{{\"build\": \"{build}\", \"campaign\": \"run-1\", \"counts\": {{\"faults\": 0, \
                 \"restarts\": 3}}, \"profile\": \"k9\", \"runs\": {{\"first\": 0, \"next\": 7}}}}"
            )
            .as_str()
        )
    );
    assert_eq!(history.lines().count(), 2);
    let range = |next: &str| {
        crate::json::parse(&format!(r#"{{"first": 0, "next": {next}}}"#)).expect("JSON")
    };
    assert_eq!(
        swept.runs,
        [
            ("upload".to_owned(), range("40")),
            ("k9".to_owned(), range("7"))
        ]
    );
    let bench = Bench::new("another-binary");
    bench.set(
        "out.listing",
        r#"{"capabilities": "profile: k9 class=control\n"}"#,
    );
    let (_, swept) = bench.swept();
    assert_eq!(swept.profiles, ["upload", "upload"]);
    assert_eq!(swept.listing, [("upload".to_owned(), None)]);
}

#[test]
fn a_listing_that_fails_or_prints_no_capabilities_ends_the_run_ahead_of_the_sweep() {
    if !alone("a_listing_that_fails_or_prints_no_capabilities_ends_the_run_ahead_of_the_sweep") {
        return;
    }
    let bench = Bench::new("");
    bench.set("exit.listing", "1");
    let (complete, swept) = bench.swept();
    assert!(!complete);
    assert_eq!(exits(&swept), [Some(1), None, None, None, None]);
    assert_eq!(swept.profiles, ["upload", "upload"]);
    assert_eq!(swept.cause, None, "a run starts from an empty record");
    let names: Vec<&str> = swept.commands.iter().map(|(name, _)| *name).collect();
    assert_eq!(names, ["listing"]);
    assert_eq!(bench.file("stand/args.sweep"), "<absent>");
    for printed in [
        r#"{"capabilities": 7}"#,
        "[]",
        r#"{"other": "profile: upload"}"#,
    ] {
        let bench = Bench::new("");
        bench.set("out.listing", printed);
        let (fault, _) = bench.sweep(&Interrupt::new());
        let shown = fault
            .expect_err("no capability listing")
            .shown()
            .to_string();
        assert_eq!(
            shown,
            "RunError: campaign sim capabilities printed no capability listing"
        );
    }
    let bench = Bench::new("");
    bench.set("out.listing", "{");
    let (fault, _) = bench.sweep(&Interrupt::new());
    let shown = fault.expect_err("no JSON").shown().to_string();
    assert!(
        shown.starts_with("RunError: cannot read ")
            && shown.contains("listing.out: JSONDecodeError: "),
        "{shown}"
    );
}

#[test]
fn a_sweep_that_accepted_no_root_is_recorded_with_its_cause_and_no_group_is_killed() {
    if !alone("a_sweep_that_accepted_no_root_is_recorded_with_its_cause_and_no_group_is_killed") {
        return;
    }
    for (exit, killed, refusal) in [
        (2, false, true),
        (3, false, false),
        (4, true, false),
        (5, true, true),
    ] {
        let bench = Bench::new("");
        bench.set("exit.sweep", &exit.to_string());
        bench.set("act.sweep", &format!("{GROUP}\ngroup \"$CGROUP/sweep\" \"\"; group \"$CGROUP/sweep/pen-1\" \"11\"; echo 'the root is held' >&2"));
        bench.set("exit.sweep-status", "1");
        bench.set("act.sweep-status", "echo 'no such root' >&2");
        let (complete, swept) = bench.swept();
        assert!(
            complete,
            "the record of exit {exit} and of sweep-status is the evidence"
        );
        assert_eq!(exits(&swept), [Some(0), Some(exit), Some(1), None, None]);
        assert_eq!(bench.killed("sweep/pen-1"), killed, "exit {exit}");
        let cause = format!(
            "campaign sweep exited {exit} and accepted no root, so no group was counted or killed"
        );
        let expected = (!killed).then_some(cause);
        assert_eq!(swept.cause.as_ref().map(ToString::to_string), expected);
        assert_eq!(swept.left_a_process, killed.then_some(1));
        let file = if refusal {
            "the root is held\n"
        } else {
            "<absent>"
        };
        assert_eq!(bench.file("out/sweep-refusal.txt"), file, "exit {exit}");
        assert_eq!(
            swept
                .status_refusal
                .as_ref()
                .map(ToString::to_string)
                .as_deref(),
            Some("no such root\n")
        );
        assert_eq!(swept.archive_build_after, None);
        assert_eq!(bench.file("out/sweep-status.json"), "<absent>");
    }
}

#[test]
fn the_copy_of_a_refused_sweep_is_redacted_whole_and_holds_no_part_of_a_split_value() {
    if !alone("the_copy_of_a_refused_sweep_is_redacted_whole_and_holds_no_part_of_a_split_value") {
        return;
    }
    let copied = |act: &str| {
        let bench = Bench::new("");
        bench.set("exit.sweep", "2");
        bench.set("act.sweep", act);
        bench.set("exit.sweep-status", "1");
        let (complete, _) = bench.swept();
        assert!(complete, "the record of exit 2 is the evidence");
        bench.file("out/sweep-refusal.txt")
    };
    let filler = "y".repeat(1990);
    let at_the_cut = format!("/usr/bin/printf 'held by /mnt/campaigns/secret %s\\n' {filler} >&2");
    assert_eq!(
        copied(&at_the_cut),
        format!("y <path> {filler}\n"),
        "2,021 code points with a path across the start of the last 2,000"
    );

    let (rest, line) = ("k".repeat(150), format!("/mnt/{}", "a".repeat(94)));
    let at_the_read = format!(
        "/usr/bin/printf 'refused at /mnt/campaigns/{rest}-secret\\n' >&2\n\
         i=0; while [ $i -lt 79 ]; do echo '{line}' >&2; i=$((i+1)); done"
    );
    assert_eq!(
        copied(&at_the_read),
        "<path>\n".repeat(79),
        "8,084 bytes, so the read of the last 8,000 starts inside the first line's path"
    );
    let whole = format!("i=0; while [ $i -lt 80 ]; do echo '{line}' >&2; i=$((i+1)); done");
    assert_eq!(
        copied(&whole),
        "<path>\n".repeat(80),
        "8,000 bytes, which the read holds whole"
    );

    let numbered = r#"/usr/bin/printf 'role arn:aws:sts::%s%s%s:assumed-role of {"uid": 1000}\n' 1234 5678 9012 >&2"#;
    assert_eq!(
        copied(numbered),
        "role arn:aws:sts::<account>:assumed-role of {\"uid\": <user>}\n",
        "an account number and a user's number under a quoted key"
    );

    let one_line = "/usr/bin/head -c 9000 /dev/zero | /usr/bin/tr '\\0' k >&2; echo >&2";
    assert_eq!(
        copied(one_line),
        "unreadable: the last 8000 bytes hold no whole line",
        "one line of 9,000 bytes and its line feed"
    );
}

#[test]
fn the_status_refusal_of_a_record_is_redacted_whole_and_cut_last() {
    if !alone("the_status_refusal_of_a_record_is_redacted_whole_and_cut_last") {
        return;
    }
    let refused = |act: &str| {
        let bench = Bench::new("");
        bench.set("exit.sweep", "2");
        bench.set("exit.sweep-status", "1");
        bench.set("act.sweep-status", act);
        let (_, swept) = bench.swept();
        swept.status_refusal.map(|refusal| refusal.to_string())
    };
    let filler = "y".repeat(1990);
    let at_the_cut = format!("/usr/bin/printf 'held by /mnt/campaigns/secret %s\\n' {filler} >&2");
    assert_eq!(
        refused(&at_the_cut),
        Some(format!("y <path> {filler}\n")),
        "2,021 code points with a path across the start of the last 2,000"
    );
    let numbered = r#"/usr/bin/printf 'role arn:aws:sts::%s%s%s:assumed-role of {"uid": 1000}\n' 1234 5678 9012 >&2"#;
    assert_eq!(
        refused(numbered).as_deref(),
        Some("role arn:aws:sts::<account>:assumed-role of {\"uid\": <user>}\n"),
        "an account number and a user's number under a quoted key"
    );
    assert_eq!(
        refused("echo 'no such root' >&2").as_deref(),
        Some("no such root\n"),
        "a refusal with no host value stands as the command wrote it"
    );
}

#[test]
fn each_later_rule_a_sweep_of_exit_0_breaks_leaves_the_run_incomplete() {
    if !alone("each_later_rule_a_sweep_of_exit_0_breaks_leaves_the_run_incomplete") {
        return;
    }
    let incomplete = |name: &str, text: &str, expected: [Option<i32>; 5]| {
        let bench = Bench::new("");
        bench.set(name, text);
        let (complete, swept) = bench.swept();
        assert!(!complete, "{name} as {text}");
        assert_eq!(exits(&swept), expected, "{name} as {text}");
        (bench, swept)
    };
    let (bench, swept) = incomplete(
        "exit.sweep-status",
        "1",
        [Some(0), Some(0), Some(1), None, None],
    );
    assert_eq!(
        swept
            .status_refusal
            .as_ref()
            .map(ToString::to_string)
            .as_deref(),
        Some("")
    );
    assert_eq!(bench.file("out/sweep-status.json"), "<absent>");
    let copied = [Some(0), Some(0), Some(0), None, None];
    for status in [
        r#"{"elapsed_s": 119.9, "profiles": {}}"#,
        r#"{"elapsed_s": 119, "profiles": {}}"#,
        r#"{"elapsed_s": "120", "profiles": {}}"#,
        r#"{"elapsed_s": true, "profiles": {}}"#,
        r#"{"elapsed_s": NaN, "profiles": {}}"#,
        r#"{"profiles": {}}"#,
        "[]",
    ] {
        let (bench, swept) = incomplete("out.sweep-status", status, copied);
        assert_ne!(
            bench.file("out/history.jsonl"),
            "<absent>",
            "the copies are written: {status}"
        );
        assert_eq!(
            swept.runs[0].1,
            crate::json::parse(r#"{"first": 0, "next": null}"#).expect("JSON")
        );
        assert_eq!(bench.file("stand/args.confirm"), "<absent>");
    }
    let (bench, swept) = incomplete(
        "exit.confirm",
        "1",
        [Some(0), Some(0), Some(0), Some(1), None],
    );
    assert_eq!(
        swept.left_a_process,
        Some(3),
        "a failed confirm's attempts are counted"
    );
    assert!(bench.killed("attempt-1"));
    let confirmed = [Some(0), Some(0), Some(0), Some(0), None];
    for report in [
        r#"{"dispatch": "queue_held"}"#,
        r#"{"dispatch": null}"#,
        "[]",
    ] {
        let (bench, _) = incomplete("out.confirm", report, confirmed);
        assert_eq!(bench.file("stand/args.findings"), "<absent>");
    }
    let failed = [Some(0), Some(0), Some(0), Some(0), Some(1)];
    let (bench, _) = incomplete("exit.findings", "1", failed);
    assert_eq!(bench.file("out/findings.json"), "<absent>");
}

#[test]
fn a_sweep_of_exit_1_is_copied_as_one_of_exit_0() {
    if !alone("a_sweep_of_exit_1_is_copied_as_one_of_exit_0") {
        return;
    }
    let bench = Bench::new("");
    bench.set("exit.sweep", "1");
    bench.set(
        "out.sweep-status",
        r#"{"elapsed_s": 120, "profiles": {"upload": {"next": 9}}}"#,
    );
    let (complete, swept) = bench.swept();
    assert!(complete);
    assert_eq!(exits(&swept), [Some(0), Some(1), Some(0), Some(0), Some(0)]);
}

#[test]
fn a_lock_another_command_holds_on_the_sweep_group_leaves_the_count_unset() {
    if !alone("a_lock_another_command_holds_on_the_sweep_group_leaves_the_count_unset") {
        return;
    }
    let bench = Bench::new("");
    fs::create_dir(bench.at("cgroup/sweep")).expect("the sweep group");
    fs::write(bench.at("cgroup/sweep/cgroup.procs"), b"").expect("the group's procs");
    let holder = File::open(bench.at("cgroup/sweep")).expect("the sweep group");
    holder.lock().expect("the lock another command holds");
    let (complete, swept) = bench.swept();
    assert!(!complete);
    assert_eq!(exits(&swept), [Some(0), Some(0), Some(0), None, None]);
    assert_eq!(swept.left_a_process, None);
    assert_eq!(
        swept.cause.as_ref().map(ToString::to_string).as_deref(),
        Some(LOCK_HELD)
    );
    assert!(!bench.killed("sweep/pen-1"));
    assert_eq!(bench.file("out/sweep-status.json"), "<absent>");
}

#[test]
fn a_sweep_a_signal_ended_and_a_stopped_run_are_incomplete_behind_the_restoration() {
    if !alone("a_sweep_a_signal_ended_and_a_stopped_run_are_incomplete_behind_the_restoration") {
        return;
    }
    let bench = Bench::new("");
    let made = bench.file("stand/act.sweep");
    bench.set("act.sweep", &format!("{made}\nkill -KILL $$"));
    let (complete, swept) = bench.swept();
    assert!(!complete);
    assert_eq!(exits(&swept), [Some(0), Some(-9), None, None, None]);
    assert_eq!(swept.left_a_process, Some(2));
    assert!(bench.killed("sweep/pen-1"));
    let bench = Bench::new("");
    let (interrupt, ready) = (Interrupt::new(), bench.at("stand/ready"));
    let stop_when_ready = || {
        let cutoff = Instant::now() + Duration::from_secs(30);
        while !ready.exists() && Instant::now() < cutoff {
            std::thread::sleep(Duration::from_millis(20));
        }
        interrupt.record(libc::SIGTERM);
    };
    let (complete, swept) = std::thread::scope(|scope| {
        let sleep = r#": > "$STAND/ready"; exec /usr/bin/sleep 600"#;
        bench.set("act.sweep", &format!("{made}\n{sleep}"));
        scope.spawn(stop_when_ready);
        bench.sweep(&interrupt)
    });
    assert!(
        ready.exists(),
        "the stand-in made its groups ahead of the stop"
    );
    assert!(!complete.expect("a stop is no fault"));
    assert_eq!(exits(&swept), [Some(0), Some(-15), None, None, None]);
    assert_eq!(
        swept.left_a_process,
        Some(2),
        "a stopped sweep's groups are counted and killed"
    );
    assert!(bench.killed("sweep/pen-1"));
    let bench = Bench::new("");
    let (interrupt, ready) = (Interrupt::new(), bench.at("stand/ready"));
    let stop_when_ready = || {
        let cutoff = Instant::now() + Duration::from_secs(30);
        while !ready.exists() && Instant::now() < cutoff {
            std::thread::sleep(Duration::from_millis(20));
        }
        interrupt.record(libc::SIGTERM);
    };
    let (complete, swept) = std::thread::scope(|scope| {
        let graceful = r#"trap 'exit 0' TERM; : > "$STAND/ready"
while :; do /usr/bin/sleep 0.05; done"#;
        bench.set("act.sweep", &format!("{made}\n{graceful}"));
        scope.spawn(stop_when_ready);
        bench.sweep(&interrupt)
    });
    assert!(
        !complete.expect("a stop is no fault"),
        "a stopped run whose sweep returns 0 is incomplete"
    );
    assert_eq!(exits(&swept), [Some(0), Some(0), None, None, None]);
    assert_eq!(swept.left_a_process, Some(2));
    assert_eq!(swept.archive_build_after, None);
    assert_eq!(swept.root_build, None);
    assert_eq!(bench.file("stand/args.sweep-status"), "<absent>");
    assert_eq!(bench.file("out/sweep-refusal.txt"), "<absent>");
}

#[test]
fn the_archives_build_is_hashed_again_and_the_checkpoint_read_where_it_stands() {
    if !alone("the_archives_build_is_hashed_again_and_the_checkpoint_read_where_it_stands") {
        return;
    }
    let bench = Bench::new("");
    let made = bench.file("stand/act.sweep");
    let rewritten =
        r#"echo changed > "${STAND%/stand}/archive/build"; /usr/bin/rm "$ROOT/sweep.json""#;
    bench.set("act.sweep", &format!("{made}\n{rewritten}"));
    let (_, swept) = bench.swept();
    assert_eq!(exits(&swept), [Some(0); 5]);
    assert!(!swept.archive_verified);
    assert_eq!(
        swept.archive_build_after.as_deref(),
        Some("7f8b1dfc466b6249f06cbe55c9174df2578e7754da793fded244ef5cba2a38f1"),
        "the digest of the build record as the sweep left it"
    );
    assert_eq!(swept.root_build, None, "a root without a checkpoint");
}

#[test]
fn a_command_that_cannot_start_and_a_count_that_fails_are_faults_behind_the_kill() {
    if !alone("a_command_that_cannot_start_and_a_count_that_fails_are_faults_behind_the_kill") {
        return;
    }
    let fault = |bench: &Bench| {
        let (fault, swept) = bench.sweep(&Interrupt::new());
        (fault.expect_err("a fault").shown().to_string(), swept)
    };
    let bench = Bench::new("");
    bench.set("act.listing", r#"/usr/bin/rm "$0""#);
    let (shown, swept) = fault(&bench);
    assert!(
        shown.starts_with("RunError: cannot start sweep: "),
        "{shown}"
    );
    assert_eq!(exits(&swept), [Some(0), None, None, None, None]);
    assert_eq!(
        swept.left_a_process,
        Some(0),
        "the count is made behind a failed start"
    );
    let bench = Bench::new("");
    let made = bench.file("stand/act.sweep");
    let unlisted = r#"/usr/bin/rm "$CGROUP/sweep/pen-1/cgroup.procs""#;
    bench.set("act.sweep", &format!("{made}\n{unlisted}"));
    let (shown, swept) = fault(&bench);
    assert_eq!(
        shown,
        "RunError: the group pen-1 stands and holds no cgroup.procs"
    );
    assert_eq!(exits(&swept), [Some(0), Some(0), None, None, None]);
    assert_eq!(swept.left_a_process, None);
    assert!(
        bench.killed("sweep/pen-1"),
        "the group is killed behind its failed count"
    );
    let bench = Bench::new("");
    bench.set("act.sweep-status", r#"/usr/bin/rm "$0""#);
    let (shown, swept) = fault(&bench);
    assert!(
        shown.starts_with("RunError: cannot start confirm: "),
        "{shown}"
    );
    assert_eq!(exits(&swept), [Some(0), Some(0), Some(0), None, None]);
    assert_eq!(
        swept.left_a_process,
        Some(2),
        "the sweep's count stands behind a failed start"
    );
    let bench = Bench::new("");
    let attempt = bench.file("stand/act.confirm");
    let unlisted = r#"/usr/bin/rm "$CGROUP/attempt-1/cgroup.procs""#;
    bench.set("act.confirm", &format!("{attempt}\n{unlisted}"));
    let (shown, swept) = fault(&bench);
    assert_eq!(
        shown,
        "RunError: the group attempt-1 stands and holds no cgroup.procs"
    );
    assert_eq!(exits(&swept), [Some(0), Some(0), Some(0), Some(0), None]);
    assert_eq!(
        swept.left_a_process, None,
        "a count that failed leaves the whole count unset"
    );
    assert!(bench.killed("attempt-1"));
}

#[test]
fn a_plan_with_a_relative_path_is_refused_ahead_of_the_first_command() {
    let mut bench = Bench::new("");
    bench.plan.scratch = PathBuf::from("roots/run-1.harness");
    let (fault, swept) = bench.sweep(&Interrupt::new());
    let shown = fault.expect_err("a relative path").shown().to_string();
    let rule = "RunError: roots/run-1.harness is no absolute path: a command runs in the \
                harness's directory";
    assert_eq!(shown, rule);
    assert!(swept.commands.is_empty());
    assert!(
        !bench.at("roots/run-1.harness/campaign").exists(),
        "no copy is staged"
    );
}

#[test]
fn a_plans_scenario_row_is_the_digest_of_its_first_row() {
    let mut bench = Bench::new("");
    let mut invariant = Object::new();
    invariant.insert("id", Value::String(Text::from("inv-1")));
    bench.plan.settings.rows[0]
        .row
        .insert("status", Value::Null);
    bench.plan.settings.rows.push(Judged {
        id: "inv-1".to_owned(),
        row: invariant,
        tool: "chaos-judge-ordering".to_owned(),
    });
    assert_eq!(bench.plan.scenario_row(), row_digest(&Object::new()));
    bench.plan.settings.rows.remove(0);
    assert_ne!(bench.plan.scenario_row(), row_digest(&Object::new()));
}

#[test]
fn a_binary_that_changed_since_its_first_hash_is_refused_at_its_copy() {
    if !alone("a_binary_that_changed_since_its_first_hash_is_refused_at_its_copy") {
        return;
    }
    let mut bench = Bench::new("");
    bench.plan.binary = "0".repeat(64);
    let (fault, swept) = bench.sweep(&Interrupt::new());
    let shown = fault.expect_err("another digest").shown().to_string();
    let rule = format!(
        "RunError: {} changed between its first hash and its copy",
        bench.plan.campaign.display()
    );
    assert_eq!(shown, rule);
    assert_eq!(swept.listing_exit, None);
    let bench = Bench::new("");
    fs::write(bench.at("roots/run-1.harness/campaign"), b"taken")
        .expect("an entry at the copy's place");
    let (fault, _) = bench.sweep(&Interrupt::new());
    let shown = fault
        .expect_err("the copy's place is taken")
        .shown()
        .to_string();
    assert!(shown.starts_with("FileExistsError: "), "{shown}");
}

#[test]
fn a_status_whose_profiles_are_no_object_stops_the_run_with_its_class() {
    if !alone("a_status_whose_profiles_are_no_object_stops_the_run_with_its_class") {
        return;
    }
    let bench = Bench::new("");
    bench.set(
        "out.sweep-status",
        r#"{"elapsed_s": 120, "profiles": ["upload"]}"#,
    );
    let (fault, swept) = bench.sweep(&Interrupt::new());
    let shown = fault.expect_err("profiles as a list").shown().to_string();
    assert_eq!(
        shown,
        "AttributeError: 'list' object has no attribute 'get'"
    );
    assert_eq!(
        swept.sweep_elapsed_s,
        Some(Value::Integer(Integer::from(120_u64)))
    );
}

#[test]
fn a_line_of_the_suspects_log_is_copied_without_wall_clock_members_or_byte_for_byte() {
    let copied = |line: &[u8]| copy_line(line).expect("a line the parser reserves memory for");
    assert_eq!(
        copied(br#"{"b": 1, "a": {"busy_us": 2, "operations_per_s": 1.5, "c": 1e3}}"#),
        b"{\"a\": {\"c\": 1000.0}, \"b\": 1}\n"
    );
    assert_eq!(copied(b" [1, 2] "), b"[1, 2]\n");
    for kept in [
        &b"{\"a\": 1, \"a\": 2}"[..],
        b"\xff",
        b"",
        b"{\"a\":",
        b"\xef\xbb\xbf{}",
    ] {
        assert_eq!(copied(kept), [kept, b"\n"].concat());
    }
}

#[test]
fn the_suspects_copy_refuses_a_link_and_a_line_past_its_bound_and_leaves_an_entry_at_its_target() {
    let scratch = Scratch::new("chaos-harness-suspects");
    let at = |name: &str| scratch.0.join(name);
    copy_suspects(&at("absent"), &at("empty")).expect("an absent log");
    assert_eq!(fs::read(at("empty")).expect("the copy"), b"");
    let taken = copy_suspects(&at("absent"), &at("empty")).expect_err("the target stands");
    assert!(taken.shown().to_string().starts_with("FileExistsError: "));
    std::os::unix::fs::symlink(at("empty"), at("link")).expect("the link");
    let linked = copy_suspects(&at("link"), &at("from-link")).expect_err("a link");
    assert!(
        linked
            .shown()
            .to_string()
            .starts_with("RunError: cannot read ")
    );
    assert!(!at("from-link").exists(), "a refused log leaves no copy");
    let most = usize::try_from(LINE_BYTES).expect("the bound");
    let mut log = vec![b'x'; most - 1];
    log.extend_from_slice(b"\n{\"a\": 1}\n");
    fs::write(at("at-bound"), &log).expect("the log");
    copy_suspects(&at("at-bound"), &at("copied")).expect("a line of the bound with its line feed");
    assert!(
        fs::read(at("copied")).expect("the copy") == log,
        "a line at the bound that is no JSON is copied whole"
    );
    log.insert(0, b'x');
    fs::write(at("past-bound"), &log).expect("the log");
    let long = copy_suspects(&at("past-bound"), &at("refused")).expect_err("a longer line");
    let rule = format!(
        "RunError: {} holds a line of more than 16777216 bytes",
        at("past-bound").display()
    );
    assert_eq!(long.shown().to_string(), rule);
}

#[test]
fn an_elapsed_time_counts_when_it_is_a_finite_number_of_at_least_the_rows_seconds() {
    let value = |text: &str| crate::json::parse(text).expect("JSON");
    let seconds = Integer::from(120_u64);
    for lasting in [
        "120",
        "121",
        "120.0",
        "1e300",
        "18446744073709551616",
        "1.8446744073709552e19",
    ] {
        assert!(lasted(&value(lasting), &seconds), "{lasting}");
    }
    for short in [
        "119", "119.999", "-1", "-0.5", "true", "\"120\"", "null", "NaN", "Infinity", "[120]",
    ] {
        assert!(!lasted(&value(short), &seconds), "{short}");
    }
    let wide = Integer::from_digits(false, "36893488147419103232").expect("2^65");
    assert!(lasted(&value("36893488147419103232"), &wide));
    assert!(lasted(&value("3.6893488147419103e19"), &wide));
    assert!(!lasted(&value("36893488147419103231"), &wide));
    assert!(!lasted(&value("3.6893488147419099e19"), &wide));
}

/// `Short` stores the input bytes. For inputs with a long run of ASCII `1`s, `Long` stores the
/// first two bytes, the length and the last five bytes.
enum Recorded {
    Short(&'static [u8]),
    Long(&'static [u8], usize, &'static [u8]),
}
use Recorded::{Long, Short};

type Row = (Recorded, &'static str, Option<&'static [u8]>);

/// Each row records the input and the frozen script's `read_json` outcome
/// under `python3 -I -B`: the words behind `cannot read <path>: `, or `OK` for a document it
/// read. `Some(line)` records the script's `copy_line` output; `None` skips the comparison.
const DOCUMENTS: [Row; 120] = [
    (Short(b"{}"), "OK", Some(b"{}\x0a")),
    (Short(b"[]"), "OK", Some(b"[]\x0a")),
    (Short(b"null"), "OK", Some(b"null\x0a")),
    (Short(b"true"), "OK", Some(b"true\x0a")),
    (Short(b"0"), "OK", Some(b"0\x0a")),
    (Short(b"-0"), "OK", Some(b"0\x0a")),
    (Short(b"1.5"), "OK", Some(b"1.5\x0a")),
    (Short(b"1e3"), "OK", Some(b"1000.0\x0a")),
    (Short(b"1E+2"), "OK", Some(b"100.0\x0a")),
    (Short(b"-1.25e-2"), "OK", Some(b"-0.0125\x0a")),
    (Short(b"\"a\""), "OK", Some(b"\"a\"\x0a")),
    (Short(b" \x09\x0d\x0a{\"a\": 1}\x0a "), "OK", Some(b"{\"a\": 1}\x0a")),
    (Short(b"{\"b\": 1, \"a\": [1, 2, {\"c\": null}]}"), "OK", Some(b"{\"a\": [1, 2, {\"c\": null}], \"b\": 1}\x0a")),
    (Short(b"{\"elapsed_s\": 1, \"x\": {\"busy_us\": 2, \"y\": [{\"runs_per_s\": 3, \"z\": 4}]}}"), "OK", Some(b"{\"x\": {\"y\": [{\"z\": 4}]}}\x0a")),
    (Short(b"NaN"), "OK", Some(b"NaN\x0a")),
    (Short(b"Infinity"), "OK", Some(b"Infinity\x0a")),
    (Short(b"-Infinity"), "OK", Some(b"-Infinity\x0a")),
    (Short(b"[NaN, Infinity, -Infinity]"), "OK", Some(b"[NaN, Infinity, -Infinity]\x0a")),
    (Short(b"1e999"), "OK", Some(b"Infinity\x0a")),
    (Short(b"-1e999"), "OK", Some(b"-Infinity\x0a")),
    (Short(b"1E400"), "OK", Some(b"Infinity\x0a")),
    (Short(b"123456789012345678901234567890"), "OK", Some(b"123456789012345678901234567890\x0a")),
    (Short(b"-123456789012345678901234567890"), "OK", Some(b"-123456789012345678901234567890\x0a")),
    (Short(b"0.1"), "OK", Some(b"0.1\x0a")),
    (Short(b"1.0"), "OK", Some(b"1.0\x0a")),
    (Short(b"1e0"), "OK", Some(b"1.0\x0a")),
    (Short(b"100000000000000000000.0"), "OK", Some(b"1e+20\x0a")),
    (Short(b"1.7976931348623157e308"), "OK", Some(b"1.7976931348623157e+308\x0a")),
    (Short(b"5e-324"), "OK", Some(b"5e-324\x0a")),
    (Short(b"2.5e-324"), "OK", Some(b"5e-324\x0a")),
    (Short(b"0.30000000000000004"), "OK", Some(b"0.30000000000000004\x0a")),
    (Short(b"1e22"), "OK", Some(b"1e+22\x0a")),
    (Short(b"1e16"), "OK", Some(b"1e+16\x0a")),
    (Short(b"123456789.123456789"), "OK", Some(b"123456789.12345679\x0a")),
    (Short(b"\"\\u00e9\""), "OK", Some(b"\"\\u00e9\"\x0a")),
    (Short(b"\"\\ud83d\\ude00\""), "OK", Some(b"\"\\ud83d\\ude00\"\x0a")),
    (Short(b"\"\\ud800\""), "OK", Some(b"\"\\ud800\"\x0a")),
    (Short(b"\"\\udc00\\ud800\""), "OK", Some(b"\"\\udc00\\ud800\"\x0a")),
    (Short(b"\"\\u0000\""), "OK", Some(b"\"\\u0000\"\x0a")),
    (Short(b"\"\\/\""), "OK", Some(b"\"/\"\x0a")),
    (Short(b"\"\\b\\f\\n\\r\\t\\\"\\\\\""), "OK", Some(b"\"\\b\\f\\n\\r\\t\\\"\\\\\"\x0a")),
    (Short(b"\"\xc3\xa9\xf0\x9f\x98\x80\""), "OK", Some(b"\"\\u00e9\\ud83d\\ude00\"\x0a")),
    (Short(b"\"\x7f\""), "OK", Some(b"\"\\u007f\"\x0a")),
    (Short(b"\"\xc3\xa9\""), "OK", Some(b"\"\\u00e9\"\x0a")),
    (Short(b"{\"a\\u0062\": 1}"), "OK", Some(b"{\"ab\": 1}\x0a")),
    (Short(b""), "JSONDecodeError: Expecting value: line 1 column 1 (char 0)", Some(b"\x0a")),
    (Short(b" "), "JSONDecodeError: Expecting value: line 1 column 2 (char 1)", Some(b" \x0a")),
    (Short(b"{"), "JSONDecodeError: Expecting property name enclosed in double quotes: line 1 column 2 (char 1)", Some(b"{\x0a")),
    (Short(b"["), "JSONDecodeError: Expecting value: line 1 column 2 (char 1)", Some(b"[\x0a")),
    (Short(b"[1,]"), "JSONDecodeError: Expecting value: line 1 column 4 (char 3)", Some(b"[1,]\x0a")),
    (Short(b"{\"a\": 1,}"), "JSONDecodeError: Expecting property name enclosed in double quotes: line 1 column 9 (char 8)", Some(b"{\"a\": 1,}\x0a")),
    (Short(b"{\"a\" 1}"), "JSONDecodeError: Expecting ':' delimiter: line 1 column 6 (char 5)", Some(b"{\"a\" 1}\x0a")),
    (Short(b"{\"a\": }"), "JSONDecodeError: Expecting value: line 1 column 7 (char 6)", Some(b"{\"a\": }\x0a")),
    (Short(b"{a: 1}"), "JSONDecodeError: Expecting property name enclosed in double quotes: line 1 column 2 (char 1)", Some(b"{a: 1}\x0a")),
    (Short(b"{'a': 1}"), "JSONDecodeError: Expecting property name enclosed in double quotes: line 1 column 2 (char 1)", Some(b"{'a': 1}\x0a")),
    (Short(b"[1 2]"), "JSONDecodeError: Expecting ',' delimiter: line 1 column 4 (char 3)", Some(b"[1 2]\x0a")),
    (Short(b"1 2"), "JSONDecodeError: Extra data: line 1 column 3 (char 2)", Some(b"1 2\x0a")),
    (Short(b"{} {}"), "JSONDecodeError: Extra data: line 1 column 4 (char 3)", Some(b"{} {}\x0a")),
    (Short(b"01"), "JSONDecodeError: Extra data: line 1 column 2 (char 1)", Some(b"01\x0a")),
    (Short(b"-"), "JSONDecodeError: Expecting value: line 1 column 1 (char 0)", Some(b"-\x0a")),
    (Short(b"+1"), "JSONDecodeError: Expecting value: line 1 column 1 (char 0)", Some(b"+1\x0a")),
    (Short(b".5"), "JSONDecodeError: Expecting value: line 1 column 1 (char 0)", Some(b".5\x0a")),
    (Short(b"1."), "JSONDecodeError: Extra data: line 1 column 2 (char 1)", Some(b"1.\x0a")),
    (Short(b"1e"), "JSONDecodeError: Extra data: line 1 column 2 (char 1)", Some(b"1e\x0a")),
    (Short(b"0x10"), "JSONDecodeError: Extra data: line 1 column 2 (char 1)", Some(b"0x10\x0a")),
    (Short(b"tru"), "JSONDecodeError: Expecting value: line 1 column 1 (char 0)", Some(b"tru\x0a")),
    (Short(b"True"), "JSONDecodeError: Expecting value: line 1 column 1 (char 0)", Some(b"True\x0a")),
    (Short(b"None"), "JSONDecodeError: Expecting value: line 1 column 1 (char 0)", Some(b"None\x0a")),
    (Short(b"nan"), "JSONDecodeError: Expecting value: line 1 column 1 (char 0)", Some(b"nan\x0a")),
    (Short(b"inf"), "JSONDecodeError: Expecting value: line 1 column 1 (char 0)", Some(b"inf\x0a")),
    (Short(b"-NaN"), "JSONDecodeError: Expecting value: line 1 column 1 (char 0)", Some(b"-NaN\x0a")),
    (Short(b"--1"), "JSONDecodeError: Expecting value: line 1 column 1 (char 0)", Some(b"--1\x0a")),
    (Short(b"\"a"), "JSONDecodeError: Unterminated string starting at: line 1 column 1 (char 0)", Some(b"\"a\x0a")),
    (Short(b"\"\\x\""), "JSONDecodeError: Invalid \\escape: line 1 column 2 (char 1)", Some(b"\"\\x\"\x0a")),
    (Short(b"\"\\u12\""), "JSONDecodeError: Invalid \\uXXXX escape: line 1 column 3 (char 2)", Some(b"\"\\u12\"\x0a")),
    (Short(b"\"\\u12G4\""), "JSONDecodeError: Invalid \\uXXXX escape: line 1 column 3 (char 2)", Some(b"\"\\u12G4\"\x0a")),
    (Short(b"\"a\x0ab\""), "JSONDecodeError: Invalid control character at: line 1 column 3 (char 2)", Some(b"\"a\x0ab\"\x0a")),
    (Short(b"\"a\x09b\""), "JSONDecodeError: Invalid control character at: line 1 column 3 (char 2)", Some(b"\"a\x09b\"\x0a")),
    (Short(b"\"\x00\""), "JSONDecodeError: Invalid control character at: line 1 column 2 (char 1)", Some(b"\"\x00\"\x0a")),
    (Short(b"\"\x1f\""), "JSONDecodeError: Invalid control character at: line 1 column 2 (char 1)", Some(b"\"\x1f\"\x0a")),
    (Short(b"\xff"), "UnicodeDecodeError: 'utf-8' codec can't decode byte 0xff in position 0: invalid start byte", Some(b"\xff\x0a")),
    (Short(b"\"\xff\""), "UnicodeDecodeError: 'utf-8' codec can't decode byte 0xff in position 1: invalid start byte", Some(b"\"\xff\"\x0a")),
    (Short(b"\xc3"), "UnicodeDecodeError: 'utf-8' codec can't decode byte 0xc3 in position 0: unexpected end of data", Some(b"\xc3\x0a")),
    (Short(b"\"\xed\xa0\x80\""), "UnicodeDecodeError: 'utf-8' codec can't decode byte 0xed in position 1: invalid continuation byte", Some(b"\"\xed\xa0\x80\"\x0a")),
    (Short(b"\xef\xbb\xbf{}"), "JSONDecodeError: Unexpected UTF-8 BOM (decode using utf-8-sig): line 1 column 1 (char 0)", Some(b"\xef\xbb\xbf{}\x0a")),
    (Short(b"\xef\xbb\xbf"), "JSONDecodeError: Unexpected UTF-8 BOM (decode using utf-8-sig): line 1 column 1 (char 0)", Some(b"\xef\xbb\xbf\x0a")),
    (Short(b"\"\xf4\x90\x80\x80\""), "UnicodeDecodeError: 'utf-8' codec can't decode byte 0xf4 in position 1: invalid continuation byte", Some(b"\"\xf4\x90\x80\x80\"\x0a")),
    (Short(b"\"\xc0\xaf\""), "UnicodeDecodeError: 'utf-8' codec can't decode byte 0xc0 in position 1: invalid start byte", Some(b"\"\xc0\xaf\"\x0a")),
    (Short(b"{\"a\": 1, \"a\": 2}"), "ValueError: the member 'a' stands twice in one object", Some(b"{\"a\": 1, \"a\": 2}\x0a")),
    (Short(b"{\"a\": {\"b\": 1, \"b\": 2}}"), "ValueError: the member 'b' stands twice in one object", Some(b"{\"a\": {\"b\": 1, \"b\": 2}}\x0a")),
    (Short(b"[{\"k\": 1, \"k\": 1}]"), "ValueError: the member 'k' stands twice in one object", Some(b"[{\"k\": 1, \"k\": 1}]\x0a")),
    (Short(b"{\"a\": 1, \"\\u0061\": 2}"), "ValueError: the member 'a' stands twice in one object", Some(b"{\"a\": 1, \"\\u0061\": 2}\x0a")),
    (Short(b"{\"kkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkk\": 1, \"kkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkk\": 2}"), "ValueError: the member 'kkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkk' stands twice in one object", Some(b"{\"kkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkk\": 1, \"kkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkk\": 2}\x0a")),
    (Short(b"{\"\\u00e9\": 1, \"\xc3\xa9\": 2}"), "ValueError: the member '\u{e9}' stands twice in one object", Some(b"{\"\\u00e9\": 1, \"\xc3\xa9\": 2}\x0a")),
    (Short(b"{\"\": 1, \"\": 2}"), "ValueError: the member '' stands twice in one object", Some(b"{\"\": 1, \"\": 2}\x0a")),
    (Long(b"11", 4300, b"11111"), "OK", None),
    (Long(b"11", 4301, b"11111"), "ValueError: Exceeds the limit (4300) for integer string conversion: value has 4301 digits; use sys.set_int_max_str_digits() to increase the limit", None),
    (Long(b"-1", 4302, b"11111"), "ValueError: Exceeds the limit (4300) for integer string conversion: value has 4301 digits; use sys.set_int_max_str_digits() to increase the limit", None),
    (Long(b"[1", 5002, b"1111]"), "ValueError: Exceeds the limit (4300) for integer string conversion: value has 5000 digits; use sys.set_int_max_str_digits() to increase the limit", None),
    (Long(b"11", 4303, b"111.0"), "OK", None),
    (Long(b"11", 4303, b"111e1"), "OK", None),
    (Short(b"{\"a\": 1}x"), "JSONDecodeError: Extra data: line 1 column 9 (char 8)", Some(b"{\"a\": 1}x\x0a")),
    (Short(b"[1]]"), "JSONDecodeError: Extra data: line 1 column 4 (char 3)", Some(b"[1]]\x0a")),
    (Short(b"{\"a\": 1}\x00"), "JSONDecodeError: Extra data: line 1 column 9 (char 8)", Some(b"{\"a\": 1}\x00\x0a")),
    (Short(b"\x00"), "JSONDecodeError: Expecting value: line 1 column 1 (char 0)", Some(b"\x00\x0a")),
    (Short(b"/* c */ 1"), "JSONDecodeError: Expecting value: line 1 column 1 (char 0)", Some(b"/* c */ 1\x0a")),
    (Short(b"[1, // c\x0a2]"), "JSONDecodeError: Expecting value: line 1 column 5 (char 4)", Some(b"[1, // c\x0a2]\x0a")),
    (Short(b"{\"a\": 1 \"b\": 2}"), "JSONDecodeError: Expecting ',' delimiter: line 1 column 9 (char 8)", Some(b"{\"a\": 1 \"b\": 2}\x0a")),
    (Short(b"[,1]"), "JSONDecodeError: Expecting value: line 1 column 2 (char 1)", Some(b"[,1]\x0a")),
    (Short(b"[1,,2]"), "JSONDecodeError: Expecting value: line 1 column 4 (char 3)", Some(b"[1,,2]\x0a")),
    (Short(b"{\"a\":1,\"b\":2,\"c\":{\"elapsed_s\":0.5,\"operations_per_s\":9},\"d\":[1.0,2e0,3E0]}"), "OK", Some(b"{\"a\": 1, \"b\": 2, \"c\": {}, \"d\": [1.0, 2.0, 3.0]}\x0a")),
    (Short(b"{\"n\": 1e400}"), "OK", Some(b"{\"n\": Infinity}\x0a")),
    (Short(b"{\"n\": -0.0}"), "OK", Some(b"{\"n\": -0.0}\x0a")),
    (Short(b"[0e0, -0e0, 0.0e5]"), "OK", Some(b"[0.0, -0.0, 0.0]\x0a")),
    (Short(b"\"\\uD83D\""), "OK", Some(b"\"\\ud83d\"\x0a")),
    (Short(b"\"\\uDE00\\uD83D\\uDE00\""), "OK", Some(b"\"\\ude00\\ud83d\\ude00\"\x0a")),
    (Short(b"\"\\ud83d\\u0041\""), "OK", Some(b"\"\\ud83dA\"\x0a")),
    (Short(b"{\"\\ud800\": 1}"), "OK", Some(b"{\"\\ud800\": 1}\x0a")),
    (Short(b"9007199254740993"), "OK", Some(b"9007199254740993\x0a")),
    (Short(b"1.2345678901234567890123"), "OK", Some(b"1.2345678901234567\x0a")),
];

#[test]
fn each_recorded_document_is_read_or_refused_in_the_scripts_words_and_copied_as_the_script_copies_it()
 {
    let scratch = Scratch::new("chaos-harness-documents");
    let path = scratch.0.join("document.json");
    let head = format!("cannot read {}: ", path.display());
    let (mut read, mut refused) = (0, 0);
    for (text, words, copied) in &DOCUMENTS {
        let text = match text {
            Short(text) => text.to_vec(),
            Long(first, length, last) => {
                let filled = length - first.len() - last.len();
                [*first, &b"1".repeat(filled), *last].concat()
            }
        };
        let shown = String::from_utf8_lossy(&text[..text.len().min(80)]).into_owned();
        fs::write(&path, &text).expect("the document");
        let said = match read_json(&path, 1 << 24) {
            Ok(_) => String::from("OK"),
            Err(fault) => {
                let said = fault.words().to_string();
                let said = said.strip_prefix(&head).map(str::to_owned);
                said.unwrap_or_else(|| panic!("{shown}: the refusal names the file"))
            }
        };
        assert_eq!(said, *words, "{shown}");
        match said.as_str() {
            "OK" => read += 1,
            _ => refused += 1,
        }
        if let Some(copied) = copied {
            let line = copy_line(&text).expect("the line is copied");
            assert_eq!(line, *copied, "{shown}");
        }
    }
    assert_eq!((read, refused), (58, 62));
}
