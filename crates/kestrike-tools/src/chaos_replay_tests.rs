use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::receipt::LIMITS;
use super::replay::replay_within;
use super::{JUDGE_WAIT, Stopped, replay};
use crate::paths::tests::Scratch;
use crate::process::{Interrupt, Interrupted};

const ROW: &str = "ks-upload-no-fault";
const RUN: &str = "fixture-upload-live";
const BUILD: &str = "9277dc4c7c8f4495390b466353e2fcf92675a2f1eb3dbef5f8720652e8fb6984";

/// The stand-in execs `/bin/sh` on the judge file in its own process, so the judge is the replay's own
/// child and a kill of that child reaches the judge.
const PYTHON: &str = r#"#!/bin/sh
{
  printf 'argv'; for word in "$@"; do printf ' <%s>' "$word"; done; printf '\n'
  printf 'cwd %s\n' "$PWD"
  printf 'stdin %s\n' "$(/usr/bin/readlink /proc/$$/fd/0)"
  printf 'mode %s\n' "$(/usr/bin/stat -c %a "$PWD")"
  printf 'group %s\n' "$(/usr/bin/cut -d ' ' -f 5 /proc/$$/stat)"
} >> "$REPLAY_LOG"
shift 2
exec /bin/sh "$@"
"#;

/// `$5` is the path the replay passes after `--receipt`.
const COPY: &str = "/bin/cp chaos/stored.json \"$5\"\n";

struct Tree {
    scratch: Scratch,
}

impl Tree {
    fn new(label: &str) -> Self {
        let scratch = Scratch::new(label);
        for directory in ["tree/chaos/receipts", "tree/chaos/runs", "under", "bin"] {
            fs::create_dir_all(scratch.0.join(directory)).expect("the directory is made");
        }
        crate::fixtures::tests::script(&scratch.0.join("bin/python3"), PYTHON);
        let tree = Self { scratch };
        tree.write(
            "chaos/project.yaml",
            "out_of_scope:\n  # the fleet\n  - the fleet\n",
        );
        tree.ledger(&format!(
            r#"{{"id": "{ROW}", "judge": "chaos/judge.sh {ROW}"}}"#
        ));
        tree.write(
            &format!("chaos/runs/{RUN}/run.json"),
            &format!(r#"{{"system_build": "{BUILD}"}}"#),
        );
        tree
    }

    fn root(&self) -> PathBuf {
        self.scratch.0.join("tree")
    }

    fn under(&self) -> PathBuf {
        self.scratch.0.join("under")
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.root().join(path);
        fs::create_dir_all(path.parent().expect("a parent")).expect("the parent is made");
        fs::write(path, text).expect("the file is written");
    }

    fn ledger(&self, rows: &str) {
        self.write(
            "chaos/ledger.json",
            &format!(r#"{{"scenarios": [{rows}]}}"#),
        );
    }

    /// [`COPY`] writes back the stored receipt byte for byte.
    fn stored(&self, receipt: &str) {
        self.write(&format!("chaos/receipts/{RUN}/{ROW}.json"), receipt);
        self.write("chaos/stored.json", receipt);
    }

    fn environ(&self) -> Vec<(OsString, OsString)> {
        vec![
            ("PATH".into(), self.scratch.0.join("bin").into()),
            ("REPLAY_LOG".into(), self.scratch.0.join("log").into()),
        ]
    }

    fn replay(&self) -> Result<Vec<String>, Stopped> {
        self.replay_within(JUDGE_WAIT, &Interrupt::new())
    }

    fn replay_within(
        &self,
        limit: Duration,
        interrupt: &Interrupt,
    ) -> Result<Vec<String>, Stopped> {
        replay_within(
            &self.root(),
            &self.under(),
            &self.environ(),
            interrupt,
            limit,
        )
        .map(|lines| lines.iter().map(ToString::to_string).collect())
    }

    fn log(&self) -> String {
        fs::read_to_string(self.scratch.0.join("log")).unwrap_or_default()
    }

    fn calls(&self) -> usize {
        self.log()
            .lines()
            .filter(|line| line.starts_with("argv"))
            .count()
    }

    fn judge(&self, text: &str) {
        self.write("chaos/judge.sh", text);
    }

    fn scratch_trees(&self) -> Vec<PathBuf> {
        fs::read_dir(self.under())
            .expect("the parent lists")
            .map(|entry| entry.expect("an entry").path())
            .collect()
    }

    fn path(&self, name: &str) -> PathBuf {
        self.scratch.0.join(name)
    }
}

fn receipt(build: &str, outcome: &str, detail: &str) -> String {
    format!(
        r#"{{"key": {{"command": ["chaos/judge.sh", "{ROW}"], "detail": "{detail}", "mode": "live", "outcome": "{outcome}", "row": "{ROW}", "system_build": "{build}"}}, "run": {{"interpreter": "3.9.25", "judged": "2026-11-24T10:27:34Z", "run_id": "{RUN}"}}}}"#
    )
}

fn held() -> String {
    receipt(BUILD, "held", "valid: 3 covered of 3 required")
}

fn path_of(line: &str) -> String {
    format!("chaos/receipts/{RUN}/{ROW}.json{line}")
}

fn snapshot(root: &Path) -> Vec<(PathBuf, u32, Vec<u8>)> {
    let mut entries = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory).expect("the directory lists") {
            let path = entry.expect("an entry").path();
            let status = fs::symlink_metadata(&path).expect("the entry's status");
            let bytes = if status.file_type().is_symlink() {
                fs::read_link(&path)
                    .expect("the link reads")
                    .into_os_string()
                    .into_encoded_bytes()
            } else if status.is_dir() {
                pending.push(path.clone());
                Vec::new()
            } else {
                fs::read(&path).expect("the file reads")
            };
            entries.push((path, status.permissions().mode(), bytes));
        }
    }
    entries.sort();
    entries
}

type Row<'a> = (&'a str, String, String, String, &'a str, &'a [&'a str]);

#[test]
fn a_receipt_passes_until_its_outcome_build_or_out_of_scope_list_is_edited() {
    let original = held();
    let broken = receipt(BUILD, "broken", "caught under the rule text");
    let capitals = format!("A{}", &BUILD[1..]);
    let written_back = format!("{COPY}exit 1\n");
    let rule = |rule: &str| format!(r#", "control": {{"expect": "{rule}"}}"#);
    let rows: [Row<'_>; 7] = [
        (
            "as recorded, at another time by another interpreter",
            original
                .replace("2026-11-24T10:27:34Z", "2000-01-01T00:00:00Z")
                .replace("3.9.25", "0"),
            original.clone(),
            String::new(),
            COPY,
            &[],
        ),
        (
            "outcome edited to broken, detail edited",
            original
                .replace("\"held\"", "\"broken\"")
                .replace("required", "required0"),
            original.clone(),
            String::new(),
            COPY,
            &["differs in key.detail, key.outcome from the receipt"],
        ),
        (
            "build in capitals, a figure and a note added, the mode removed, out_of_scope empty",
            receipt(&capitals, "held", "valid: 3 covered of 3 required")
                .replace("\"mode\": \"live\", ", "\"figure\": {\"k\": 1}, ")
                .replacen('{', "{\"note\": 1, ", 1),
            original.clone(),
            String::new(),
            COPY,
            &[
                "not 64 lowercase hexadecimal digits",
                "differs in key.figure, key.mode, key.system_build, note from the receipt",
                "no out_of_scope list",
            ],
        ),
        (
            "exit 1 beside a held receipt",
            original.clone(),
            original.clone(),
            String::new(),
            &written_back,
            &["its judge exits 1 and writes the outcome 'held'"],
        ),
        (
            "broken with the row's rule text",
            broken.clone(),
            broken.clone(),
            rule("the rule text"),
            &written_back,
            &[],
        ),
        (
            "broken without the row's rule text",
            broken.clone(),
            broken.clone(),
            rule("another rule"),
            &written_back,
            &["holds no rule text"],
        ),
        (
            "broken for a row with no control",
            broken.clone(),
            broken,
            String::new(),
            &written_back,
            &["holds no rule text"],
        ),
    ];
    for (case, stored, written, control, judge, refused) in rows {
        let tree = Tree::new("replay-rows");
        tree.stored(&stored);
        tree.write("chaos/stored.json", &written);
        tree.judge(judge);
        tree.ledger(&format!(
            r#"{{"id": "{ROW}", "judge": "chaos/judge.sh {ROW}"{control}}}"#
        ));
        if case.contains("out_of_scope empty") {
            tree.write(
                "chaos/project.yaml",
                "out_of_scope: []\nx:\n  - the fleet\n",
            );
        }
        let lines = tree.replay().expect("the replay returns its lines");
        assert_eq!(lines.len(), refused.len(), "{case}: {lines:?}");
        for text in refused {
            assert!(
                lines.iter().any(|line| line.contains(text)),
                "{case}: {text} in {lines:?}"
            );
        }
    }
    let tree = Tree::new("replay-absent");
    tree.stored(&original);
    tree.ledger(&format!(
        r#"{{"id": "{ROW}", "judge": "chaos/judges/core/absent.py {ROW}"}}"#
    ));
    let lines = tree.replay().expect("the replay returns its lines");
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(
        lines[0].contains("has no receipt of its judge to compare with"),
        "{lines:?}"
    );
}

fn lines_of(tree: &Tree) -> Vec<String> {
    tree.replay().expect("the replay returns its lines")
}

#[test]
fn a_build_that_is_not_64_lowercase_hexadecimal_digits_is_refused_in_a_receipt_and_in_a_run() {
    let tree = Tree::new("replay-build");
    tree.stored(&receipt("x", "held", "valid"));
    tree.judge(COPY);
    assert_eq!(
        lines_of(&tree),
        [path_of(
            " has system_build 'x', not 64 lowercase hexadecimal digits"
        )]
    );
    let tree = Tree::new("replay-run-build");
    tree.write(
        &format!("chaos/runs/{RUN}/run.json"),
        r#"{"system_build": 1}"#,
    );
    assert_eq!(
        lines_of(&tree),
        [format!(
            "chaos/runs/{RUN}/run.json has system_build 1, not 64 lowercase hexadecimal digits"
        )]
    );
}

#[test]
fn a_judge_that_writes_no_receipt_is_refused_with_its_exit_and_standard_error() {
    let tree = Tree::new("replay-no-receipt");
    tree.stored(&held());
    tree.judge("printf '  boom\\n' >&2\nexit 2\n");
    assert_eq!(
        lines_of(&tree),
        [path_of(&format!(
            " has no receipt of its judge to compare with on chaos/runs/{RUN}: No such file or directory (os error 2); the judge exits 2 with 'boom'"
        ))]
    );
}

#[test]
fn a_field_that_differs_from_the_judge_s_receipt_is_refused_with_its_standard_output() {
    let tree = Tree::new("replay-differs");
    tree.stored(&held());
    tree.write(
        "chaos/stored.json",
        &receipt(BUILD, "held", "another detail"),
    );
    tree.judge(&format!("{COPY}printf '{ROW}: held\\n'\n"));
    assert_eq!(
        lines_of(&tree),
        [path_of(&format!(
            " differs in key.detail from the receipt its judge writes on chaos/runs/{RUN}; the judge exits 0 with '{ROW}: held'"
        ))]
    );
}

#[test]
fn an_exit_that_is_not_the_written_outcome_s_is_refused() {
    let tree = Tree::new("replay-exit");
    tree.stored(&held());
    tree.judge(&format!("{COPY}exit 3\n"));
    assert_eq!(
        lines_of(&tree),
        [path_of(&format!(
            ": its judge exits 3 and writes the outcome 'held' on chaos/runs/{RUN}, which is not the outcome of that exit"
        ))]
    );
}

#[test]
fn a_broken_receipt_without_the_row_s_rule_text_is_refused() {
    let tree = Tree::new("replay-rule");
    tree.stored(&receipt(BUILD, "broken", "caught"));
    tree.judge(&format!("{COPY}exit 1\n"));
    tree.ledger(&format!(
        r#"{{"id": "{ROW}", "judge": "chaos/judge.sh {ROW}", "control": {{"expect": "the rule text"}}}}"#
    ));
    assert_eq!(
        lines_of(&tree),
        [path_of(
            " is broken and its detail holds no rule text the row expects of a control: 'the rule text'"
        )]
    );
}

#[test]
fn an_empty_out_of_scope_list_is_refused() {
    let tree = Tree::new("replay-scope");
    tree.write("chaos/project.yaml", "out_of_scope: []\n");
    assert_eq!(
        lines_of(&tree),
        ["chaos/project.yaml has no out_of_scope list or an empty one"]
    );
}

#[test]
fn an_unreadable_ledger_replaces_the_refusals_before_it_and_the_runs_are_still_read() {
    let tree = Tree::new("replay-ledger");
    tree.write("chaos/project.yaml", "out_of_scope: []\n");
    tree.write("chaos/ledger.json", "{");
    tree.stored(&held());
    tree.judge(COPY);
    tree.write(
        &format!("chaos/runs/{RUN}/run.json"),
        r#"{"system_build": "x"}"#,
    );
    let lines = lines_of(&tree);
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(
        lines[0].starts_with("cannot read chaos/project.yaml, chaos/ledger.json or chaos/: "),
        "{lines:?}"
    );
    assert!(lines[1].starts_with(&format!("chaos/runs/{RUN}/run.json has system_build 'x'")));
    assert_eq!(
        tree.calls(),
        0,
        "no judge starts behind the ledger's refusal"
    );
}

#[test]
fn a_fifo_under_chaos_ends_the_copy_and_starts_no_judge() {
    let tree = Tree::new("replay-fifo");
    tree.stored(&held());
    tree.judge(COPY);
    assert_eq!(lines_of(&tree), Vec::<String>::new());
    assert_eq!(
        tree.calls(),
        1,
        "the receipt starts its judge beside a plain tree"
    );
    let fifo = std::ffi::CString::new(
        tree.root()
            .join("chaos/pipe")
            .into_os_string()
            .into_encoded_bytes(),
    )
    .expect("a path without NUL");
    // SAFETY: `fifo` is a NUL-terminated path that outlives the call, which reads it alone.
    assert_eq!(
        unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) },
        0,
        "the FIFO is made"
    );
    let lines = lines_of(&tree);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(
        lines[0].contains("is a FIFO, a socket or a device"),
        "{lines:?}"
    );
    assert_eq!(tree.calls(), 1, "the FIFO's tree starts no judge");
}

#[test]
fn a_receipt_that_cannot_be_replayed_gives_that_line_alone_even_with_a_bad_build() {
    let tree = Tree::new("replay-unreplayable");
    tree.stored(&held().replace(&format!("\"row\": \"{ROW}\""), "\"row\": \"zzz\""));
    assert_eq!(
        lines_of(&tree),
        [path_of(
            " cannot be replayed: the ledger names no row 'zzz'"
        )]
    );
    tree.stored(
        &receipt("x", "held", "valid").replace(&format!("\"row\": \"{ROW}\""), "\"row\": \"zzz\""),
    );
    assert_eq!(
        lines_of(&tree),
        [path_of(
            " cannot be replayed: the ledger names no row 'zzz'"
        )]
    );
    assert_eq!(tree.calls(), 0);
}

#[test]
fn a_run_record_that_is_no_json_cannot_be_read() {
    let tree = Tree::new("replay-run-json");
    tree.write(&format!("chaos/runs/{RUN}/run.json"), "{");
    let lines = lines_of(&tree);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(
        lines[0].starts_with(&format!("chaos/runs/{RUN}/run.json cannot be read: ")),
        "{lines:?}"
    );
}

#[test]
fn a_receipt_under_fences_and_a_row_without_a_receipt_start_no_judge() {
    let tree = Tree::new("replay-fences");
    tree.write(&format!("chaos/receipts/fences/{ROW}.json"), &held());
    tree.write("chaos/stored.json", &held());
    tree.judge(COPY);
    assert_eq!(lines_of(&tree), Vec::<String>::new());
    assert_eq!(
        tree.calls(),
        0,
        "neither the fence receipt nor the ledger row starts a judge"
    );
    tree.write(&format!("chaos/receipts/other/{ROW}.json"), &held());
    assert_eq!(lines_of(&tree), Vec::<String>::new());
    assert_eq!(
        tree.calls(),
        1,
        "the same receipt in another directory starts its judge"
    );
}

#[test]
fn the_lines_follow_the_receipts_by_path_components_and_then_the_runs() {
    let tree = Tree::new("replay-order");
    tree.judge(&format!("{COPY}exit 3\n"));
    tree.write("chaos/stored.json", &held());
    for run in ["a-b", "a"] {
        tree.write(
            &format!("chaos/receipts/{run}/{ROW}.json"),
            &receipt("x", "held", "valid"),
        );
    }
    tree.write(&format!("chaos/runs/{RUN}/run.json"), "{}");
    let lines = lines_of(&tree);
    let starts: Vec<&str> = lines
        .iter()
        .map(|line| line.split([' ', ':']).next().expect("a path"))
        .collect();
    assert_eq!(
        starts,
        [
            "chaos/receipts/a/ks-upload-no-fault.json",
            "chaos/receipts/a/ks-upload-no-fault.json",
            "chaos/receipts/a/ks-upload-no-fault.json",
            "chaos/receipts/a-b/ks-upload-no-fault.json",
            "chaos/receipts/a-b/ks-upload-no-fault.json",
            "chaos/receipts/a-b/ks-upload-no-fault.json",
            "chaos/runs/fixture-upload-live/run.json",
        ],
        "{lines:?}"
    );
    assert!(lines[0].contains("has system_build 'x'"), "{lines:?}");
    assert!(
        lines[1].contains("differs in key.detail, key.system_build"),
        "{lines:?}"
    );
    assert!(lines[2].contains("its judge exits 3"), "{lines:?}");
}

#[test]
fn the_judge_starts_with_its_isolating_options_in_the_scratch_tree_on_the_null_device() {
    let tree = Tree::new("replay-start");
    tree.stored(&held());
    tree.judge(COPY);
    assert_eq!(lines_of(&tree), Vec::<String>::new());
    let log = tree.log();
    let field = |name: &str| {
        log.lines()
            .find_map(|line| line.strip_prefix(name))
            .unwrap_or_else(|| panic!("{name} in {log}"))
            .to_owned()
    };
    assert_eq!(
        field("argv "),
        format!(
            "<-I> <-B> <chaos/judge.sh> <{ROW}> <--evidence> <chaos/runs/{RUN}> <--receipt> <chaos/receipts/{RUN}/{ROW}.json>"
        )
    );
    assert_eq!(field("stdin "), "/dev/null");
    assert_eq!(field("mode "), "700");
    // SAFETY: `getpgrp` takes no argument and cannot fail.
    let group = unsafe { libc::getpgrp() };
    assert_eq!(
        field("group "),
        group.to_string(),
        "the judge runs in the caller's process group"
    );
    let cwd = PathBuf::from(field("cwd "));
    assert_eq!(cwd.parent(), Some(tree.under().as_path()));
    let name = cwd
        .file_name()
        .and_then(|name| name.to_str())
        .expect("a UTF-8 name");
    assert_eq!(
        name.strip_prefix("chaos-replay-").map(str::len),
        Some(8),
        "{name}"
    );
}

#[test]
fn a_judge_file_or_run_id_outside_the_copy_and_a_judge_word_that_starts_with_a_hyphen_are_passed_as_written()
 {
    let tree = Tree::new("replay-kept");
    let outside = tree.path("outside.sh");
    fs::write(&outside, COPY).expect("the outside judge is written");
    tree.ledger(&format!(
        r#"{{"id": "{ROW}", "judge": "{} {ROW}"}}"#,
        outside.display()
    ));
    tree.stored(&held().replace(&format!("\"run_id\": \"{RUN}\""), "\"run_id\": \"../../x\""));
    let lines = lines_of(&tree);
    assert!(
        lines
            .iter()
            .all(|line| !line.contains("cannot be replayed")),
        "{lines:?}"
    );
    assert!(
        tree.log().contains(&format!(
            "<-I> <-B> <{}> <{ROW}> <--evidence> <chaos/runs/../../x>",
            outside.display()
        )),
        "{}",
        tree.log()
    );
    let tree = Tree::new("replay-hyphen");
    tree.stored(&held());
    tree.ledger(&format!(r#"{{"id": "{ROW}", "judge": "-c {ROW}"}}"#));
    let _ = lines_of(&tree);
    assert!(
        tree.log().contains(&format!("argv <-I> <-B> <-c> <{ROW}>")),
        "{}",
        tree.log()
    );
}

#[test]
fn a_python3_that_cannot_be_started_makes_the_receipt_unreplayable() {
    let tree = Tree::new("replay-no-python");
    tree.stored(&held());
    fs::remove_file(tree.path("bin/python3")).expect("the stand-in is removed");
    assert_eq!(
        lines_of(&tree),
        [path_of(
            " cannot be replayed: python3 cannot be started: No such file or directory (os error 2)"
        )]
    );
}

#[test]
fn the_receipts_are_the_entries_the_pattern_names() {
    let tree = Tree::new("replay-pattern");
    tree.judge(COPY);
    tree.write("chaos/stored.json", &held());
    let receipts = tree.root().join("chaos/receipts");
    tree.write(&format!("chaos/receipts/{RUN}/.hidden.json"), &held());
    tree.write(&format!("chaos/receipts/{RUN}/UPPER.JSON"), &held());
    fs::create_dir_all(receipts.join(format!("{RUN}/directory.json"))).expect("made");
    symlink(
        "missing.json",
        receipts.join(format!("{RUN}/dangling.json")),
    )
    .expect("linked");
    fs::create_dir_all(tree.path("elsewhere")).expect("made");
    fs::write(tree.path("elsewhere/linked.json"), held()).expect("written");
    symlink(tree.path("elsewhere"), receipts.join("linked")).expect("linked");
    let lines = lines_of(&tree);
    let named: Vec<&str> = lines
        .iter()
        .map(|line| line.split(' ').next().expect("a path"))
        .collect();
    assert_eq!(
        named,
        [
            format!("chaos/receipts/{RUN}/dangling.json"),
            format!("chaos/receipts/{RUN}/directory.json"),
        ],
        "{lines:?}"
    );
    assert!(
        lines
            .iter()
            .all(|line| line.contains(" cannot be replayed: ")),
        "{lines:?}"
    );
    assert_eq!(
        tree.calls(),
        2,
        "the hidden receipt and the linked directory's receipt start judges"
    );
}

#[test]
fn a_denied_receipt_directory_and_a_dangling_run_record_give_no_line() {
    let tree = Tree::new("replay-denied");
    tree.stored(&receipt("x", "held", "valid"));
    tree.judge(COPY);
    let target = tree.path("run-target.json");
    fs::write(&target, r#"{"system_build": "y"}"#).expect("written");
    fs::create_dir_all(tree.root().join("chaos/runs/linked-run")).expect("made");
    symlink(&target, tree.root().join("chaos/runs/linked-run/run.json")).expect("linked");
    assert_eq!(
        lines_of(&tree).len(),
        2,
        "the readable receipt and the reached run record"
    );
    let directory = tree.root().join(format!("chaos/receipts/{RUN}"));
    fs::set_permissions(&directory, fs::Permissions::from_mode(0)).expect("denied");
    fs::remove_file(&target).expect("the link's target is removed");
    let denied = fs::read_dir(&directory).is_err();
    let lines = lines_of(&tree);
    fs::set_permissions(&directory, fs::Permissions::from_mode(0o700)).expect("opened again");
    if denied {
        assert_eq!(lines, Vec::<String>::new());
        assert_eq!(
            tree.calls(),
            1,
            "the denied directory's receipt starts no judge"
        );
    }
}

/// A `SLEEPER` judge records its process id and start time; both name the same process after
/// `exec /bin/sleep`.
const SLEEPER: &str = "read -r stat < /proc/$$/stat\nprintf '%s\\n' \"$stat\" > \"$REPLAY_LOG.tmp\"\n/bin/mv \"$REPLAY_LOG.tmp\" \"$REPLAY_LOG.started\"\nexec /bin/sleep \"$(/bin/cat chaos/seconds)\"\n";

fn started(tree: &Tree) -> Option<(u32, String)> {
    pid_and_start(&fs::read_to_string(tree.path("log.started")).ok()?)
}

fn pid_and_start(stat: &str) -> Option<(u32, String)> {
    let pid = stat.split(' ').next()?.parse().ok()?;
    let rest = &stat[stat.rfind(')')? + 2..];
    Some((pid, rest.split(' ').nth(19)?.to_owned()))
}

/// `gone` holds once no process has `pid` with the start time `start`, so a reused id reads as gone.
fn gone(pid: u32, start: &str) -> bool {
    fs::read_to_string(format!("/proc/{pid}/stat"))
        .ok()
        .and_then(|stat| pid_and_start(&stat))
        .is_none_or(|(_, now)| now != start)
}

#[test]
fn a_judge_past_the_limit_is_killed_and_reaped_and_one_inside_it_is_not() {
    for (limit, seconds, past) in [
        (Duration::from_millis(300), "30", true),
        (Duration::from_secs(20), "0.5", false),
    ] {
        let tree = Tree::new("replay-limit");
        tree.stored(&held());
        tree.judge(SLEEPER);
        tree.write("chaos/seconds", seconds);
        let begun = Instant::now();
        let lines = tree.replay_within(limit, &Interrupt::new()).expect("lines");
        let (pid, start) = started(&tree).expect("the judge started");
        if past {
            assert_eq!(
                lines,
                [path_of(
                    " cannot be replayed: the judge ran past 0.3 seconds"
                )]
            );
            assert!(
                begun.elapsed() < Duration::from_secs(10),
                "{:?}",
                begun.elapsed()
            );
        } else {
            assert!(
                lines.iter().all(|line| !line.contains("ran past")),
                "{lines:?}"
            );
        }
        assert!(
            gone(pid, &start),
            "the judge {pid} is reaped before the return"
        );
    }
}

#[test]
fn the_replay_hands_each_judge_the_harness_wait() {
    let tree = Tree::new("replay-wait");
    tree.stored(&held());
    tree.judge(COPY);
    LIMITS.with_borrow_mut(Vec::clear);
    let lines = replay(
        &tree.root(),
        &tree.under(),
        &tree.environ(),
        &Interrupt::new(),
    );
    assert_eq!(lines, Ok(Vec::new()));
    assert_eq!(LIMITS.with_borrow(Clone::clone), [JUDGE_WAIT]);
    let harness = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../chaos/harness/run_scenario.py");
    let text = fs::read_to_string(harness).expect("the harness reads");
    let wait = text
        .lines()
        .find_map(|line| line.strip_prefix("JUDGE_WAIT_S = "))
        .expect("the harness states JUDGE_WAIT_S");
    assert_eq!(
        Duration::from_secs(wait.parse().expect("whole seconds")),
        JUDGE_WAIT
    );
}

#[test]
fn a_signal_recorded_while_a_judge_runs_kills_that_judge_and_removes_the_scratch_tree() {
    let tree = Tree::new("replay-signal");
    tree.stored(&held());
    tree.judge(SLEEPER);
    tree.write("chaos/seconds", "600");
    let interrupt = Interrupt::new();
    let (stopped, elapsed) = std::thread::scope(|scope| {
        let signaller = scope.spawn(|| {
            let begun = Instant::now();
            while started(&tree).is_none() && begun.elapsed() < Duration::from_secs(30) {
                std::thread::sleep(Duration::from_millis(5));
            }
            interrupt.record(libc::SIGTERM);
            Instant::now()
        });
        let stopped = tree.replay_within(JUDGE_WAIT, &interrupt);
        let returned = Instant::now();
        let signalled = signaller.join().expect("the signalling thread ends");
        (stopped, returned.saturating_duration_since(signalled))
    });
    assert_eq!(
        stopped,
        Err(Stopped::Interrupted(Interrupted(libc::SIGTERM)))
    );
    let (pid, start) = started(&tree).expect("the judge started");
    assert!(gone(pid, &start), "the judge {pid} is killed and reaped");
    assert!(
        elapsed < Duration::from_secs(5),
        "the replay returned {elapsed:?} after the signal"
    );
    assert_eq!(tree.scratch_trees(), Vec::<PathBuf>::new());
}

#[test]
fn a_signal_recorded_before_the_first_judge_starts_none() {
    for recorded in [false, true] {
        let tree = Tree::new("replay-early-signal");
        tree.stored(&held());
        tree.judge(COPY);
        let interrupt = Interrupt::new();
        if recorded {
            interrupt.record(libc::SIGINT);
        }
        let replayed = tree.replay_within(JUDGE_WAIT, &interrupt);
        if recorded {
            assert_eq!(
                replayed,
                Err(Stopped::Interrupted(Interrupted(libc::SIGINT)))
            );
            assert_eq!(tree.calls(), 0, "no judge starts behind the signal");
        } else {
            assert_eq!(replayed, Ok(Vec::new()));
            assert_eq!(
                tree.calls(),
                1,
                "the same tree without the signal starts its judge"
            );
        }
        assert_eq!(tree.scratch_trees(), Vec::<PathBuf>::new());
    }
}

#[test]
fn every_return_removes_the_scratch_tree_that_stood_while_the_judge_ran() {
    let tree = Tree::new("replay-removed");
    tree.stored(&receipt("x", "held", "valid"));
    tree.judge(&format!(
        "{COPY}/bin/ls -d \"$PWD\" > \"$REPLAY_LOG.seen\"\n"
    ));
    assert_eq!(lines_of(&tree).len(), 1);
    let seen = fs::read_to_string(tree.path("log.seen")).expect("the judge listed its directory");
    assert!(
        seen.trim().starts_with(&tree.under().display().to_string()),
        "{seen}"
    );
    assert!(
        !Path::new(seen.trim()).exists(),
        "the tree the judge ran in is gone"
    );
    assert_eq!(tree.scratch_trees(), Vec::<PathBuf>::new(), "after lines");
    let tree = Tree::new("replay-removed-none");
    assert_eq!(lines_of(&tree), Vec::<String>::new());
    assert_eq!(tree.scratch_trees(), Vec::<PathBuf>::new(), "after no line");
    let tree = Tree::new("replay-removed-ledger");
    tree.write("chaos/ledger.json", "{");
    assert_eq!(lines_of(&tree).len(), 1);
    assert_eq!(
        tree.scratch_trees(),
        Vec::<PathBuf>::new(),
        "after the ledger's refusal"
    );
}

#[test]
fn a_scratch_parent_that_is_missing_stops_the_replay_with_its_sentence() {
    let tree = Tree::new("replay-parent");
    let missing = tree.path("missing");
    let stopped = replay(&tree.root(), &missing, &tree.environ(), &Interrupt::new());
    let Err(Stopped::Scratch(sentence)) = stopped else {
        panic!("{stopped:?}");
    };
    assert!(
        sentence.starts_with("the scratch tree cannot be made under "),
        "{sentence}"
    );
    assert!(!missing.exists());
}

#[test]
fn the_tree_under_judgment_is_left_as_it_was() {
    for writes in [false, true] {
        let tree = Tree::new("replay-unchanged");
        tree.stored(&held());
        symlink("receipts", tree.root().join("chaos/link")).expect("linked");
        let marker = tree.root().join("chaos/marker");
        let judge = if writes {
            format!("{COPY}printf x > '{}'\n", marker.display())
        } else {
            COPY.to_owned()
        };
        tree.judge(&judge);
        let before = snapshot(&tree.root());
        assert_eq!(lines_of(&tree), Vec::<String>::new());
        if writes {
            assert_ne!(
                snapshot(&tree.root()),
                before,
                "a judge that writes into the tree is seen"
            );
        } else {
            assert_eq!(snapshot(&tree.root()), before);
        }
    }
}
