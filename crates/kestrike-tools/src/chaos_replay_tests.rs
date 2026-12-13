use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::copy::COPYING;
use super::receipt::{self, Failed, Judging, LIMITS, Ledger, Top, Unheld, exposed, owned_by};
use super::replay::{replay_within, sources, unopened};
use super::{JUDGE_WAIT, Stopped, replay};
use crate::json;
use crate::judges;
use crate::paths::tests::{Scratch, held_beneath, names_in};
use crate::process::{Interrupt, Interrupted};
use crate::process_support::{Stat, marker, records};
use crate::restart::{Start, runs_its_own_rows, started_again};

#[path = "../tests/chaos_receipt_replay/watch.rs"]
mod watch;
use watch::Watch;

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
  printf 'flags %s\n' "$(/usr/bin/sed -n 's/^flags:[[:space:]]*//p' /proc/$$/fdinfo/0)"
  /usr/bin/tr '\0' '\n' < /proc/$$/environ | /usr/bin/sort | /usr/bin/sed 's/^/environ /'
  printf 'mode %s\n' "$(/usr/bin/stat -c %a "$PWD")"
  printf 'group %s\n' "$(/usr/bin/cut -d ' ' -f 5 /proc/$$/stat)"
} >> "$REPLAY_LOG"
shift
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
        fs::set_permissions(scratch.0.join("under"), fs::Permissions::from_mode(0o700))
            .expect("the scratch parent is set to 0700");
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
        sourced(&tree.root());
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
        let under = fs::canonicalize(self.under()).unwrap_or_else(|_| self.under());
        vec![
            ("PATH".into(), self.scratch.0.join("bin").into()),
            ("REPLAY_LOG".into(), self.scratch.0.join("log").into()),
            ("UNDER".into(), under.into()),
            ("OTHER".into(), self.scratch.0.join("other").into()),
            ("TREE".into(), self.root().into()),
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
            Path::new("python3"),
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
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(
        lines[0].ends_with(&format!(
            ": its judge exits 127 and gives no verdict on chaos/runs/{RUN}"
        )),
        "{lines:?}"
    );
    assert!(
        lines[1].contains("has no receipt of its judge to compare with"),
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

/// A judge writes its receipt and a signal ends it before it reports a verdict. The replay
/// states the signal as the judge's exit, which the pre-push row reads as a judge that decided
/// nothing: its case `a_diagnostic_of_a_receipt_the_replay_did_not_judge_refuses_beside_an_equal_one_at_the_base`
/// holds this line's words.
#[test]
fn a_judge_that_a_signal_ends_behind_its_receipt_is_named_with_the_signal() {
    let tree = Tree::new("replay-killed");
    tree.stored(&held());
    tree.judge(&format!("{COPY}kill -KILL $$\n"));
    assert_eq!(
        lines_of(&tree),
        [
            path_of(&format!(
                ": its judge exits -9 and gives no verdict on chaos/runs/{RUN}"
            )),
            path_of(&format!(
                ": its judge exits -9 and writes the outcome 'held' on chaos/runs/{RUN}, which is not the outcome of that exit"
            ))
        ]
    );
    assert_eq!(tree.calls(), 1, "the judge ran and wrote its receipt");
}

#[test]
fn an_exit_that_is_not_the_written_outcome_s_is_refused() {
    let tree = Tree::new("replay-exit");
    tree.stored(&held());
    tree.judge(&format!("{COPY}exit 3\n"));
    assert_eq!(
        lines_of(&tree),
        [
            path_of(&format!(
                ": its judge exits 3 and gives no verdict on chaos/runs/{RUN}"
            )),
            path_of(&format!(
                ": its judge exits 3 and writes the outcome 'held' on chaos/runs/{RUN}, which is not the outcome of that exit"
            ))
        ]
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
            "chaos/receipts/a/ks-upload-no-fault.json",
            "chaos/receipts/a-b/ks-upload-no-fault.json",
            "chaos/receipts/a-b/ks-upload-no-fault.json",
            "chaos/receipts/a-b/ks-upload-no-fault.json",
            "chaos/receipts/a-b/ks-upload-no-fault.json",
            "chaos/runs/fixture-upload-live/run.json",
        ],
        "{lines:?}"
    );
    assert!(lines[0].contains("has system_build 'x'"), "{lines:?}");
    assert!(
        lines[1].ends_with(&format!(
            ": its judge exits 3 and gives no verdict on chaos/runs/{RUN}"
        )),
        "{lines:?}"
    );
    assert!(
        lines[2].contains("differs in key.detail, key.system_build"),
        "{lines:?}"
    );
    assert!(
        lines[3].contains("its judge exits 3 and writes the outcome 'held'"),
        "{lines:?}"
    );
}

#[test]
fn the_judge_starts_with_its_isolating_options_in_the_scratch_tree_on_the_null_device() {
    let tree = Tree::new("replay-start");
    tree.stored(&held());
    tree.judge(COPY);
    let mut environ = tree.environ();
    environ.push(("TMPDIR".into(), tree.path("a temporary directory").into()));
    let lines = replay_within(
        &tree.root(),
        &tree.under(),
        &environ,
        &Interrupt::new(),
        Path::new("python3"),
        JUDGE_WAIT,
    );
    assert_eq!(lines, Ok(Vec::new()));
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
            "<.> <chaos/judge.sh> <{ROW}> <--evidence> <chaos/runs/{RUN}> <--receipt> <chaos/receipts/{RUN}/{ROW}.json>"
        )
    );
    assert_eq!(field("stdin "), "/dev/null");
    let flags = u32::from_str_radix(&field("flags "), 8).expect("octal flags");
    assert_eq!(
        flags & 0o3,
        0o2,
        "the judge's standard input opens for reading and writing"
    );
    assert!(
        std::env::vars_os().any(|(name, _)| name != "PATH" && name != "REPLAY_LOG"),
        "the test process holds a variable outside the given pairs"
    );
    let mut given: Vec<String> = environ
        .iter()
        .map(|(name, value)| format!("{}={}", name.display(), value.display()))
        .collect();
    given.sort();
    assert_eq!(
        log.lines()
            .filter_map(|line| line.strip_prefix("environ "))
            .collect::<Vec<_>>(),
        given,
        "the judge starts with the given environment alone"
    );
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
            "<.> <{}> <{ROW}> <--evidence> <chaos/runs/../../x>",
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
        tree.log().contains(&format!("argv <.> <-c> <{ROW}>")),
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
            " cannot be replayed: the judge cannot be started: No such file or directory (os error 2)"
        )]
    );
}

/// A `python3` without an interpreter line makes the receipt unreplayable with the kernel's
/// `ENOEXEC`, and its text never runs. The same marker under an interpreter line ahead of the
/// stand-in's own text runs, and the replay judges the receipt.
#[test]
fn a_python3_without_an_interpreter_line_makes_the_receipt_unreplayable_and_no_shell_runs_it() {
    for interpreter in [false, true] {
        let tree = Tree::new("replay-refused-python");
        tree.stored(&held());
        tree.judge(COPY);
        let stand_in = tree.path("bin/python3");
        let own = fs::read_to_string(&stand_in).expect("the stand-in reads");
        let body = own
            .strip_prefix("#!/bin/sh\n")
            .expect("the stand-in starts with its interpreter line");
        let line = if interpreter { "#!/bin/sh\n" } else { "" };
        fs::remove_file(&stand_in).expect("the stand-in is removed");
        crate::fixtures::tests::script(
            &stand_in,
            &format!("{line}echo ran > \"${{0%/*}}/ran\"\n{body}"),
        );
        let lines = lines_of(&tree);
        assert_eq!(tree.path("bin/ran").exists(), interpreter);
        if interpreter {
            assert_eq!(lines, Vec::<String>::new());
            assert_eq!(tree.calls(), 1, "{}", tree.log());
        } else {
            assert_eq!(
                lines,
                [path_of(
                    " cannot be replayed: the judge cannot be started: Exec format error (os error 8)"
                )]
            );
        }
    }
}

/// A relative entry of the judge's `PATH` is read against the held top: a `python3` under that
/// entry of the held top starts, in the held top, where another directory took the top's name
/// too, and holds no variable of the test process beside the ones it is given. A `python3` under
/// the same entry of the directory that took the name starts no judge.
#[test]
fn a_relative_entry_of_the_judge_s_path_is_read_against_the_held_top() {
    let probe = crate::process::tests::probe(crate::process::tests::ambient());
    let text = format!(
        "#!/bin/sh\n/bin/pwd -P > \"$0.where\"\n\
         {probe}\n"
    );
    for (replaced, in_held) in [(false, true), (true, true), (true, false)] {
        let tree = Tree::new("replay-relative-path");
        let (scratch, top) = held_top(&tree);
        let place = if replaced {
            taken(&tree, &scratch)
        } else {
            scratch.clone()
        };
        let home = if in_held { &place } else { &scratch };
        fs::create_dir(home.join("rel")).expect("the entry's directory is made");
        crate::fixtures::tests::script(&home.join("rel/python3"), &text);
        let ledger = Ledger::new(&json::parse("{}").expect("the ledger parses")).expect("no rows");
        let environ = vec![("PATH".into(), "rel".into())];
        let interrupt = Interrupt::new();
        let judging = Judging {
            top: &top,
            environ: &environ,
            interrupt: &interrupt,
            limit: JUDGE_WAIT,
            ledger: &ledger,
            program: Path::new("python3"),
            sources: &|| Ok(()),
        };
        let started = receipt::started(&judging, &[]).map_err(in_words);
        let arm = format!("replaced {replaced}, in the held top {in_held}");
        if in_held {
            let output = started.unwrap_or_else(|error| panic!("{arm}: {error}"));
            assert!(output.status.success(), "{arm}: {output:?}");
            assert_eq!(output.stdout, b"absent\n", "{arm}");
            let ran = fs::read_to_string(place.join("rel/python3.where")).expect("the place");
            assert_eq!(
                Path::new(ran.trim_end()),
                fs::canonicalize(&place).expect("the held top resolves"),
                "{arm}"
            );
        } else {
            assert_eq!(
                started.map(|output| output.status),
                Err(
                    "refused: the judge cannot be started: No such file or directory (os error 2)"
                        .to_owned()
                ),
                "{arm}"
            );
            assert!(!scratch.join("rel/python3.where").exists(), "{arm}");
        }
    }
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
fn a_dangling_run_record_gives_no_line_and_a_denied_receipt_listing_gives_its_one_line() {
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
    fs::remove_file(&target).expect("the link's target is removed");
    let judged = [path_of(
        " has system_build 'x', not 64 lowercase hexadecimal digits",
    )];
    assert_eq!(
        lines_of(&tree),
        judged,
        "the dangling run record gives no line"
    );
    // A listing the system denies names no receipt, so the replay judges none and says so: the
    // one line stands for the whole tree, and the readable receipt's line is not beside it.
    let receipts = tree.root().join("chaos/receipts");
    for directory in [receipts.join(RUN), receipts] {
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o0)).expect("denied");
        let denied = fs::read_dir(&directory).is_err();
        let calls = tree.calls();
        let lines = lines_of(&tree);
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o700)).expect("opened again");
        if !denied {
            eprintln!("the denied listing is passed over: root lists the locked directory");
            return;
        }
        assert_eq!(
            lines,
            [format!(
                "cannot list the receipts or the runs: {}: Permission denied (os error 13)",
                directory.display()
            )]
        );
        assert_eq!(
            tree.calls(),
            calls,
            "the denied directory's receipt starts no judge"
        );
        assert_eq!(lines_of(&tree), judged, "the listing is whole again");
    }
}

/// A `SLEEPER` judge records its process id and start time; both name the same process after
/// `exec /bin/sleep`.
const SLEEPER: &str = "read -r stat < /proc/$$/stat\nprintf '%s\\n' \"$stat\" > \"$REPLAY_LOG.tmp\"\n/bin/mv \"$REPLAY_LOG.tmp\" \"$REPLAY_LOG.started\"\nexec /bin/sleep \"$(/bin/cat chaos/seconds)\"\n";

fn started(tree: &Tree) -> Option<Stat> {
    records(&tree.path("log.started")).ok()?.into_iter().next()
}

/// `gone` holds once no process has the judge's id with the judge's start time, so a reused id reads
/// as gone.
fn gone(judge: &Stat) -> bool {
    Stat::read(judge.pid)
        .expect("the judge's record reads")
        .is_none_or(|now| now.start != judge.start)
}

/// `exited` holds while the judge stands exited and unreaped under its id and start time.
fn exited(judge: &Stat) -> bool {
    Stat::read(judge.pid)
        .ok()
        .flatten()
        .is_some_and(|now| now.start == judge.start && now.state == b'Z')
}

#[test]
fn a_judge_past_the_limit_is_killed_and_reaped_and_one_inside_it_is_not() {
    for (limit, seconds, past) in [
        (Duration::from_millis(2500), "30", true),
        (Duration::from_secs(20), "0.5", false),
    ] {
        let tree = Tree::new("replay-limit");
        tree.stored(&held());
        tree.judge(SLEEPER);
        tree.write("chaos/seconds", seconds);
        let begun = Instant::now();
        let lines = tree.replay_within(limit, &Interrupt::new()).expect("lines");
        let judge = started(&tree).expect("the judge started");
        if past {
            assert_eq!(
                lines,
                [path_of(
                    " cannot be replayed: the judge ran past 2.5 seconds"
                )]
            );
            assert!(
                begun.elapsed() >= limit && begun.elapsed() < Duration::from_secs(10),
                "{:?}",
                begun.elapsed()
            );
        } else {
            assert_eq!(
                lines,
                [path_of(&format!(
                    " has no receipt of its judge to compare with on chaos/runs/{RUN}: No such file or directory (os error 2); the judge exits 0 with ''"
                ))],
                "the judge inside the limit ends at its own exit"
            );
        }
        assert!(
            gone(&judge),
            "the judge {} is reaped before the return",
            judge.pid
        );
    }
}

static STALLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static RESUMED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The id of the thread the handler holds, 0 for none. A delivery to another thread returns at once,
/// as one does that was pending when the case unblocked the signal.
static ARMED: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
/// Set by a delivery to the armed thread that the handler let pass: the thread stood outside a
/// blocked system call.
static MISSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the delivery whose saved registers `context` holds ended a system call with `EINTR`: the
/// register of the call's result then holds `-EINTR`. Of the replaying thread's waits, a handler
/// ends the sleep of its capture's pause that way. Its waits for a child and for a lock restart
/// under `SA_RESTART`, and for a restarted call that register holds the call's number on x86_64
/// and its first argument on aarch64. On an architecture with no arm here the function reads no
/// register and counts every delivery as one that ended a call.
///
/// # Safety
///
/// `context` is the third argument of a handler installed with `SA_SIGINFO`.
unsafe fn ended_a_blocked_call(context: *mut libc::c_void) -> bool {
    let context = context.cast::<libc::ucontext_t>();
    // SAFETY: the kernel hands such a handler a valid `ucontext_t` that outlives the handler.
    #[cfg(target_arch = "x86_64")]
    let result = Some(unsafe { (*context).uc_mcontext.gregs[libc::REG_RAX as usize] });
    // SAFETY: as above.
    #[cfg(target_arch = "aarch64")]
    let result = Some(unsafe { (*context).uc_mcontext.regs[0] }.cast_signed());
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    let result = None::<i64>;
    result.is_none_or(|result| result == -i64::from(libc::EINTR))
}

/// # Safety
///
/// The kernel calls `stall` as a handler installed with `SA_SIGINFO`, which makes `context` the
/// saved `ucontext_t` of the delivery.
unsafe extern "C" fn stall(
    _signal: libc::c_int,
    _info: *mut libc::siginfo_t,
    context: *mut libc::c_void,
) {
    use std::sync::atomic::Ordering;
    // SAFETY: `gettid` takes no argument. `context` is what `ended_a_blocked_call` requires, by
    // this function's own contract. `__errno_location` returns a pointer to the calling
    // thread's `errno` that remains valid for the thread's lifetime. `poll` with a null array and a
    // count of 0 reads no caller memory.
    unsafe {
        if ARMED.load(Ordering::SeqCst) != libc::gettid() {
            return;
        }
        if !ended_a_blocked_call(context) {
            MISSED.store(true, Ordering::SeqCst);
            return;
        }
        let errno = libc::__errno_location();
        let found = *errno;
        STALLED.store(true, Ordering::SeqCst);
        while !RESUMED.load(Ordering::SeqCst) {
            libc::poll(std::ptr::null_mut(), 0, 1);
        }
        *errno = found;
    }
}

struct Resumed;

impl Drop for Resumed {
    fn drop(&mut self) {
        RESUMED.store(true, std::sync::atomic::Ordering::SeqCst);
        ARMED.store(0, std::sync::atomic::Ordering::SeqCst);
    }
}

/// The stalling handler of SIGUSR2 with the signal unblocked in the calling thread. Its drop, on that
/// thread, puts back the disposition and the signal mask that stood before.
struct Stalling {
    found: libc::sigaction,
    mask: libc::sigset_t,
}

impl Stalling {
    fn installed() -> Self {
        // SAFETY: all-zero bytes are a valid `sigaction` and a valid `sigset_t`. `stall` calls only
        // async-signal-safe functions. `sigaction` writes the replaced disposition into `found` and
        // `pthread_sigmask` the replaced mask into `mask`; both outlive the calls.
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            let handler: unsafe extern "C" fn(_, _, _) = stall;
            action.sa_sigaction = handler as usize;
            action.sa_flags = libc::SA_RESTART | libc::SA_SIGINFO;
            libc::sigemptyset(&mut action.sa_mask);
            let mut found: libc::sigaction = std::mem::zeroed();
            assert_eq!(libc::sigaction(libc::SIGUSR2, &action, &mut found), 0);
            let mut only: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut only);
            libc::sigaddset(&mut only, libc::SIGUSR2);
            let mut mask: libc::sigset_t = std::mem::zeroed();
            assert_eq!(
                libc::pthread_sigmask(libc::SIG_UNBLOCK, &only, &mut mask),
                0
            );
            Self { found, mask }
        }
    }
}

impl Drop for Stalling {
    fn drop(&mut self) {
        RESUMED.store(true, std::sync::atomic::Ordering::SeqCst);
        ARMED.store(0, std::sync::atomic::Ordering::SeqCst);
        // SAFETY: `self.found` is the disposition and `self.mask` the signal mask that
        // `Stalling::installed` read on this thread.
        unsafe {
            libc::sigaction(libc::SIGUSR2, &self.found, std::ptr::null_mut());
            libc::pthread_sigmask(libc::SIG_SETMASK, &self.mask, std::ptr::null_mut());
        }
    }
}

const LATE: &str = "read -r stat < /proc/$$/stat\nprintf '%s\\n' \"$stat\" > \"$REPLAY_LOG.tmp\"\n/bin/mv \"$REPLAY_LOG.tmp\" \"$REPLAY_LOG.started\"\nwhile [ ! -e \"$REPLAY_LOG.go\" ]; do /bin/sleep 0.01; done\n/bin/cp chaos/stored.json \"$5\" && : > \"$REPLAY_LOG.written\"\n";

fn pausing(thread: libc::pid_t) -> bool {
    fs::read_to_string(format!("/proc/self/task/{thread}/syscall")).is_ok_and(|call| {
        call.split_whitespace()
            .next()
            .and_then(|number| number.parse::<libc::c_long>().ok())
            .is_some_and(|number| {
                number == libc::SYS_nanosleep || number == libc::SYS_clock_nanosleep
            })
    })
}

fn until(what: &str, mut holds: impl FnMut() -> bool) {
    let begun = Instant::now();
    while !holds() {
        assert!(begun.elapsed() < Duration::from_secs(60), "{what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn a_judge_that_ends_inside_the_last_pause_before_the_limit_is_compared_and_one_behind_it_is_not() {
    use std::sync::atomic::Ordering;
    const LIMIT: Duration = Duration::from_secs(10);
    for inside in [true, false] {
        let tree = Tree::new("replay-last-pause");
        tree.stored(&held());
        tree.write(
            "chaos/stored.json",
            &receipt(BUILD, "held", "another detail"),
        );
        tree.judge(LATE);
        STALLED.store(false, Ordering::SeqCst);
        RESUMED.store(false, Ordering::SeqCst);
        ARMED.store(0, Ordering::SeqCst);
        let stalling = Stalling::installed();
        // SAFETY: `pthread_self` and `gettid` take no argument and identify the calling thread.
        let (replayer, thread) = unsafe { (libc::pthread_self(), libc::gettid()) };
        if cfg!(any(target_arch = "x86_64", target_arch = "aarch64")) {
            // A signal this thread sends itself is delivered at that call's return, outside a
            // blocked call, and the handler lets it pass. With `RESUMED` set a handler that held
            // the delivery would record the hold and return.
            RESUMED.store(true, Ordering::SeqCst);
            MISSED.store(false, Ordering::SeqCst);
            ARMED.store(thread, Ordering::SeqCst);
            // SAFETY: `replayer` is the calling thread.
            assert_eq!(unsafe { libc::pthread_kill(replayer, libc::SIGUSR2) }, 0);
            let passed = MISSED.load(Ordering::SeqCst) && !STALLED.load(Ordering::SeqCst);
            assert!(passed, "a delivery outside a blocked call is let pass");
            RESUMED.store(false, Ordering::SeqCst);
            ARMED.store(0, Ordering::SeqCst);
        }
        let lines = std::thread::scope(|scope| {
            scope.spawn(|| {
                let _resumed = Resumed;
                until("the judge starts", || started(&tree).is_some());
                let judge = started(&tree).expect("the judge started");
                ARMED.store(thread, Ordering::SeqCst);
                // On x86_64 and aarch64 the handler holds the thread only where its delivery ended
                // the pause itself, so a signal that reached a turn already begun is sent again at
                // the next pause. On another architecture the handler holds every delivery.
                until(
                    "the replaying thread is held in a pause of its capture",
                    || {
                        if pausing(thread) {
                            MISSED.store(false, Ordering::SeqCst);
                            // SAFETY: `replayer` is the thread that runs this scope, and the scope
                            // joins the signalling thread before the scope returns, so `replayer`
                            // remains valid during `pthread_kill`.
                            assert_eq!(unsafe { libc::pthread_kill(replayer, libc::SIGUSR2) }, 0);
                            until("the signal is delivered", || {
                                STALLED.load(Ordering::SeqCst) || MISSED.load(Ordering::SeqCst)
                            });
                        }
                        STALLED.load(Ordering::SeqCst)
                    },
                );
                let passed = Instant::now() + LIMIT + Duration::from_millis(50);
                let behind = || Instant::now() >= passed;
                if !inside {
                    until("the limit passes", behind);
                }
                fs::write(tree.path("log.go"), "").expect("the judge is released");
                until("the judge exits", || exited(&judge));
                until("the limit passes", behind);
            });
            tree.replay_within(LIMIT, &Interrupt::new())
        });
        drop(stalling);
        assert!(
            tree.path("log.written").exists(),
            "{inside}: the judge wrote its receipt"
        );
        let expected = if inside {
            path_of(&format!(
                " differs in key.detail from the receipt its judge writes on chaos/runs/{RUN}; the judge exits 0 with ''"
            ))
        } else {
            path_of(" cannot be replayed: the judge ran past 10 seconds")
        };
        assert_eq!(lines, Ok(vec![expected]), "{inside}");
        let judge = started(&tree).expect("the judge started");
        assert!(gone(&judge), "{inside}: the judge {} is reaped", judge.pid);
        assert_eq!(tree.scratch_trees(), Vec::<PathBuf>::new(), "{inside}");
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
        Path::new("python3"),
    );
    assert_eq!(lines, Ok(Vec::new()));
    assert_eq!(LIMITS.with_borrow(Clone::clone), [JUDGE_WAIT]);
    assert_eq!(JUDGE_WAIT, Duration::from_secs(600));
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
            let signalled = Instant::now();
            interrupt.record(libc::SIGTERM);
            signalled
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
    let judge = started(&tree).expect("the judge started");
    assert!(gone(&judge), "the judge {} is killed and reaped", judge.pid);
    assert!(
        elapsed < Duration::from_secs(5),
        "the replay returned {elapsed:?} after the signal"
    );
    assert_eq!(tree.scratch_trees(), Vec::<PathBuf>::new());
}

/// `Hooked` clears `COPYING` on return or panic unwinding.
struct Hooked;

impl Drop for Hooked {
    fn drop(&mut self) {
        COPYING.with_borrow_mut(|hook| *hook = None);
    }
}

/// The signalled arm records SIGINT from the copy's hook at the source `chaos/bulk/1`, one of three,
/// so the signal stands while the copy is unfinished. The replay then returns the interruption with
/// zero judge starts and removes its scratch tree. The control iteration creates a fresh tree and
/// starts its judge once.
#[test]
fn a_signal_recorded_before_the_first_judge_starts_none() {
    for recorded in [false, true] {
        let tree = Tree::new("replay-early-signal");
        tree.stored(&held());
        tree.judge(COPY);
        for at in 0..3 {
            tree.write(&format!("chaos/bulk/{at}"), "x");
        }
        LIMITS.with_borrow_mut(Vec::clear);
        let interrupt = std::sync::Arc::new(Interrupt::new());
        let fired = std::rc::Rc::new(std::cell::Cell::new(0));
        let _hooked = Hooked;
        if recorded {
            let (interrupt, fired) = (
                std::sync::Arc::clone(&interrupt),
                std::rc::Rc::clone(&fired),
            );
            let hook = move |source: &Path| {
                if source.ends_with("chaos/bulk/1") {
                    interrupt.record(libc::SIGINT);
                    fired.set(fired.get() + 1);
                }
            };
            COPYING.with_borrow_mut(|installed| *installed = Some(Box::new(hook)));
        }
        let replayed = tree.replay_within(JUDGE_WAIT, &interrupt);
        let attempts = LIMITS.with_borrow(Vec::len);
        assert_eq!(tree.scratch_trees(), Vec::<PathBuf>::new());
        if recorded {
            assert_eq!(
                fired.get(),
                1,
                "the hook records the signal inside the copy"
            );
            assert_eq!(
                replayed,
                Err(Stopped::Interrupted(Interrupted(libc::SIGINT)))
            );
            assert_eq!(attempts, 0, "no start is attempted behind the signal");
            assert_eq!(tree.calls(), 0, "no judge starts behind the signal");
        } else {
            assert_eq!(replayed, Ok(Vec::new()));
            assert_eq!(attempts, 1);
            assert_eq!(
                tree.calls(),
                1,
                "the same tree without the signal starts its judge"
            );
        }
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
    let stopped = replay(
        &tree.root(),
        &missing,
        &tree.environ(),
        &Interrupt::new(),
        Path::new("python3"),
    );
    let Err(Stopped::Scratch(sentence)) = stopped else {
        panic!("{stopped:?}");
    };
    assert_eq!(
        sentence,
        format!(
            "the scratch tree cannot be made under {}: No such file or directory (os error 2)",
            missing.display()
        )
    );
    assert!(!missing.exists());
    let interrupt = Interrupt::new();
    interrupt.record(libc::SIGTERM);
    assert_eq!(
        replay(
            &tree.root(),
            &missing,
            &tree.environ(),
            &interrupt,
            Path::new("python3")
        ),
        Err(Stopped::Interrupted(Interrupted(libc::SIGTERM))),
        "the recorded signal decides beside a parent that cannot be made"
    );
    assert!(!missing.exists());
    assert_eq!(tree.calls(), 0);
}

const EMPTY_PARENT_ROLE: &str = "KESTRIKE_CHAOS_REPLAY_EMPTY_PARENT_ROLE";
const EMPTY_PARENT_STARTED: &str = "KESTRIKE_CHAOS_REPLAY_EMPTY_PARENT_STARTED";

#[test]
fn an_empty_scratch_parent_stops_the_replay_and_the_working_directory_gains_no_entry() {
    if started_again(EMPTY_PARENT_STARTED).is_some() {
        let under = std::env::var_os(EMPTY_PARENT_ROLE).expect("the role is given a parent");
        let here = std::env::current_dir().expect("the working directory");
        let tree = Tree::new("replay-empty-parent");
        tree.stored(&held());
        tree.judge(COPY);
        let result = replay(
            &tree.root(),
            Path::new(&under),
            &tree.environ(),
            &Interrupt::new(),
            Path::new("python3"),
        );
        let log = tree.log();
        let judged_here = log
            .lines()
            .filter_map(|line| line.strip_prefix("cwd "))
            .any(|directory| Path::new(directory).starts_with(&here));
        let left = fs::read_dir(&here).map_or(usize::MAX, Iterator::count);
        let code = match result {
            Err(Stopped::Scratch(sentence))
                if sentence == "the scratch tree cannot be made under an empty path"
                    && tree.calls() == 0
                    && left == 0 =>
            {
                0
            }
            Ok(lines) if lines.is_empty() && judged_here && left == 0 => 4,
            _ => 3,
        };
        drop(tree);
        std::process::exit(code);
    }
    let name = module_path!()
        .split_once("::")
        .map_or("", |(_, rest)| rest)
        .to_owned()
        + "::an_empty_scratch_parent_stops_the_replay_and_the_working_directory_gains_no_entry";
    let scratch = Scratch::new("replay-empty-parent-cwd");
    let role = |under: &str| {
        let mut command =
            std::process::Command::new(std::env::current_exe().expect("the test executable"));
        command
            .args([name.as_str(), "--exact", "--test-threads=1"])
            .env(EMPTY_PARENT_ROLE, under)
            .current_dir(&scratch.0)
            .stdin(std::process::Stdio::null());
        let start = Start::of(&mut command, EMPTY_PARENT_STARTED);
        let output = command.output().expect("the role runs");
        (
            output.status.code(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
            start,
        )
    };
    let (code, stderr, start) = role("");
    assert_eq!(code, Some(0), "the empty parent is refused: {stderr}");
    start.expect_taken();
    let (code, stderr, start) = role(".");
    assert_eq!(
        code,
        Some(4),
        "the working directory by its name holds the scratch tree while the judge runs: {stderr}"
    );
    start.expect_taken();
}

#[test]
fn the_replay_roles_run_only_with_the_token_of_their_start() {
    runs_its_own_rows(
        module_path!(),
        "an_empty_scratch_parent_stops_the_replay_and_the_working_directory_gains_no_entry",
        EMPTY_PARENT_STARTED,
        &[EMPTY_PARENT_ROLE],
        2,
    );
    runs_its_own_rows(
        module_path!(),
        "a_judge_reads_the_null_device_where_the_caller_s_standard_input_is_closed",
        CLOSED_STDIN_ROLE,
        &[],
        1,
    );
    runs_its_own_rows(
        module_path!(),
        "a_judge_starts_with_the_standard_descriptors_and_none_of_the_replay_s",
        DESCRIPTORS_ROLE,
        &[],
        2,
    );
}

#[test]
fn the_tree_under_judgment_is_left_as_it_was() {
    for writes in [false, true] {
        let tree = Tree::new("replay-unchanged");
        tree.stored(&held());
        symlink("receipts", tree.root().join("chaos/link")).expect("linked");
        let judge = if writes {
            format!("{COPY}printf x > \"$TREE/chaos/marker\"\n")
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

fn rooted() -> bool {
    // SAFETY: `geteuid` takes no argument and cannot fail.
    unsafe { libc::geteuid() == 0 }
}

fn sourced(root: &Path) {
    let package = Path::new(env!("CARGO_MANIFEST_DIR"));
    for file in judges::files("chaos_judges").expect("the build hashes the judges") {
        let target = root.join(judges::PACKAGE).join(file);
        fs::create_dir_all(target.parent().expect("a parent")).expect("the parent is made");
        fs::copy(package.join(file), &target).expect("the source is copied");
    }
}

#[test]
fn the_scratch_tree_s_copies_of_the_judges_sources_give_the_build_s_digest() {
    let tree = Tree::new("replay-sources");
    let scratch = tree.path("scratch");
    fs::create_dir(&scratch).expect("the scratch is made");
    let before = judges::tree_digest("chaos_judges", &scratch);
    assert!(before.is_err(), "an empty tree has no digest: {before:?}");
    sources(&tree.root(), &scratch).expect("the sources are copied");
    let digest = judges::tree_digest("chaos_judges", &scratch).expect("the copies are read");
    assert_eq!(Some(digest.as_str()), judges::digest("chaos_judges"));
    let package = scratch.join(judges::PACKAGE);
    for directory in [scratch.join("crates"), package.clone(), package.join("src")] {
        let status = fs::symlink_metadata(&directory).expect("the directory stands");
        assert!(status.is_dir(), "{}", directory.display());
        assert_eq!(status.mode() & 0o777, 0o700, "{}", directory.display());
    }
}

#[test]
fn a_missing_source_of_the_judges_ends_the_replay_before_any_judge_starts() {
    for missing in [false, true] {
        let tree = Tree::new("replay-missing-source");
        tree.stored(&held());
        tree.judge(COPY);
        let first = judges::files("chaos_judges").expect("the build hashes the judges")[0];
        let path = tree.root().join(judges::PACKAGE).join(first);
        if missing {
            fs::remove_file(&path).expect("the source is removed");
        }
        let lines = lines_of(&tree);
        if missing {
            assert_eq!(lines.len(), 1, "{lines:?}");
            assert!(
                lines[0].contains(" cannot be replayed: cannot copy the judges' sources: ")
                    && lines[0].contains(first),
                "{lines:?}"
            );
            assert_eq!(tree.calls(), 0);
        } else {
            assert_eq!(lines, Vec::<String>::new());
            assert_eq!(tree.calls(), 1);
        }
    }
}

#[test]
fn a_tree_whose_receipts_start_no_judge_needs_no_source_of_the_judges() {
    for receipt in [false, true] {
        let tree = Tree::new("replay-no-judge-sources");
        fs::remove_dir_all(tree.root().join("crates")).expect("the sources are removed");
        if receipt {
            tree.stored(&held());
            tree.judge(COPY);
        }
        let lines = lines_of(&tree);
        if receipt {
            assert_eq!(lines.len(), 1, "{lines:?}");
            assert!(
                lines[0].contains("cannot copy the judges' sources: "),
                "{lines:?}"
            );
        } else {
            assert_eq!(lines, Vec::<String>::new());
        }
        assert_eq!(tree.calls(), 0);
    }
}

#[test]
fn a_denied_status_read_of_a_run_or_of_its_record_gives_its_one_line_and_no_run_line() {
    let tree = Tree::new("replay-denied-entry");
    fs::remove_dir_all(tree.root().join("chaos/runs")).expect("the runs are cleared");
    let locked = tree.path("locked");
    fs::create_dir_all(locked.join("inner")).expect("made");
    fs::write(locked.join("run.json"), r#"{"system_build": "x"}"#).expect("written");
    let runs_dir = tree.root().join("chaos/runs");
    fs::create_dir(&runs_dir).expect("the runs directory is made");
    let runs: Vec<String> = (0..20).map(|at| format!("r{at:02}")).collect();
    for run in &runs {
        tree.write(
            &format!("chaos/runs/{run}/run.json"),
            r#"{"system_build": "x"}"#,
        );
    }
    let line = |run: &str| {
        format!(
            "chaos/runs/{run}/run.json has system_build 'x', not 64 lowercase hexadecimal digits"
        )
    };
    let all: Vec<String> = runs.iter().map(|run| line(run)).collect();
    // `r09-entry` links to a directory below `locked`, whose status the system denies once
    // `locked` grants no search; `r09-record` links to `locked` itself, whose status stays
    // readable while that of its `run.json` is denied.
    for (name, target, denied_path) in [
        ("r09-entry", locked.join("inner"), "r09-entry".to_owned()),
        (
            "r09-record",
            locked.clone(),
            "r09-record/run.json".to_owned(),
        ),
    ] {
        let link = runs_dir.join(name);
        symlink(&target, &link).expect("linked");
        let mut readable = all.clone();
        if name == "r09-record" {
            readable.insert(10, line(name));
        }
        assert_eq!(
            lines_of(&tree),
            readable,
            "every run is read beside a readable link"
        );
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o0)).expect("denied");
        let lines = lines_of(&tree);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).expect("opened again");
        if rooted() {
            eprintln!("the denied walk is passed over: root reads the locked directory");
            return;
        }
        // The walk names no run behind a denied read, so no run's line stands beside the
        // refusal, the lines of the runs listed ahead of the link included.
        assert_eq!(
            lines,
            [format!(
                "cannot list the receipts or the runs: {}: Permission denied (os error 13)",
                runs_dir.join(&denied_path).display()
            )]
        );
        fs::remove_file(&link).expect("the link is removed");
    }
    assert_eq!(lines_of(&tree), all);
}

#[test]
fn a_denied_listing_of_chaos_runs_gives_its_one_line() {
    let tree = Tree::new("replay-denied-runs");
    tree.write(
        &format!("chaos/runs/{RUN}/run.json"),
        r#"{"system_build": "x"}"#,
    );
    assert_eq!(lines_of(&tree).len(), 1, "the readable run is refused");
    let runs = tree.root().join("chaos/runs");
    fs::set_permissions(&runs, fs::Permissions::from_mode(0o0)).expect("denied");
    let lines = lines_of(&tree);
    fs::set_permissions(&runs, fs::Permissions::from_mode(0o700)).expect("opened again");
    if !rooted() {
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(
            lines[0].starts_with("cannot list the receipts or the runs: ")
                && lines[0].ends_with("/chaos/runs: Permission denied (os error 13)"),
            "the listing's line alone, in place of the copy's, and no run line: {lines:?}"
        );
    } else {
        eprintln!("the denied listing is passed over: root lists the locked directory");
    }
}

#[test]
fn a_listing_that_fails_otherwise_gives_its_one_line() {
    let long = "n".repeat(300);
    let tree = Tree::new("replay-unlisted-runs");
    tree.stored(&receipt("x", "held", "valid"));
    tree.judge(COPY);
    symlink(&long, tree.root().join("chaos/runs/long")).expect("linked");
    let lines = lines_of(&tree);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(
        lines[0].starts_with("cannot list the receipts or the runs: ")
            && lines[0].ends_with("File name too long (os error 36)"),
        "{lines:?}"
    );
    let tree = Tree::new("replay-unlisted-receipts");
    tree.stored(&held());
    tree.judge(COPY);
    tree.write(
        &format!("chaos/runs/{RUN}/run.json"),
        r#"{"system_build": "x"}"#,
    );
    symlink(&long, tree.root().join("chaos/receipts/long")).expect("linked");
    let lines = lines_of(&tree);
    assert_eq!(lines.len(), 1, "no run line follows: {lines:?}");
    assert!(
        lines[0].starts_with("cannot list the receipts or the runs: "),
        "{lines:?}"
    );
    assert_eq!(tree.calls(), 0);
}

#[test]
fn each_verdict_exit_meets_its_own_outcome_and_every_other_exit_is_stated_beside_an_equal_receipt()
{
    let unjudged = |code: i32| {
        path_of(&format!(
            ": its judge exits {code} and gives no verdict on chaos/runs/{RUN}"
        ))
    };
    let outcome_line = |code: i32, outcome: &str| {
        path_of(&format!(
            ": its judge exits {code} and writes the outcome {outcome} on chaos/runs/{RUN}, which is not the outcome of that exit"
        ))
    };
    let rows: [(&str, i32, &str, Vec<String>); 6] = [
        ("exit 0", 0, "\"held\"", Vec::new()),
        ("exit 2", 2, "\"invalid\"", Vec::new()),
        ("exit 3", 3, "\"incomplete\"", vec![unjudged(3)]),
        ("exit 7", 7, "null", vec![unjudged(7)]),
        ("kill -KILL $$", -9, "null", vec![unjudged(-9)]),
        (
            "exit 7",
            7,
            "\"held\"",
            vec![unjudged(7), outcome_line(7, "'held'")],
        ),
    ];
    for (ending, code, outcome, expected) in rows {
        let tree = Tree::new("replay-exits");
        tree.stored(&held().replace("\"outcome\": \"held\"", &format!("\"outcome\": {outcome}")));
        tree.judge(&format!("{COPY}{ending}\n"));
        assert_eq!(lines_of(&tree), expected, "exit {code} beside {outcome}");
        assert_eq!(tree.calls(), 1, "the judge ran and wrote its receipt");
    }
}

#[test]
fn a_broken_detail_holds_the_rule_as_a_substring_a_list_member_or_an_object_key() {
    let rule = "the rule text";
    let rows = [
        (format!("\"x {rule} y\""), true),
        (format!("[\"{rule}\"]"), true),
        (format!("{{\"{rule}\": 1}}"), true),
        (format!("[\"x {rule} y\"]"), false),
        (format!("{{\"x\": \"{rule}\"}}"), false),
    ];
    for (detail, held_) in rows {
        let tree = Tree::new("replay-holds");
        tree.stored(
            &receipt(BUILD, "broken", "D")
                .replace("\"detail\": \"D\"", &format!("\"detail\": {detail}")),
        );
        tree.judge(&format!("{COPY}exit 1\n"));
        tree.ledger(&format!(
            r#"{{"id": "{ROW}", "judge": "chaos/judge.sh {ROW}", "control": {{"expect": "{rule}"}}}}"#
        ));
        let lines = lines_of(&tree);
        if held_ {
            assert_eq!(lines, Vec::<String>::new(), "{detail}");
        } else {
            assert_eq!(
                lines,
                [path_of(&format!(
                    " is broken and its detail holds no rule text the row expects of a control: '{rule}'"
                ))],
                "{detail}"
            );
        }
    }
}

#[test]
fn an_environment_name_that_holds_an_equals_sign_starts_no_judge() {
    for bad in [false, true] {
        let tree = Tree::new("replay-environ-name");
        tree.stored(&held());
        tree.judge(COPY);
        let mut environ = tree.environ();
        let name = if bad { "A=B" } else { "AB" };
        environ.push((name.into(), "C".into()));
        let lines = replay_within(
            &tree.root(),
            &tree.under(),
            &environ,
            &Interrupt::new(),
            Path::new("python3"),
            JUDGE_WAIT,
        )
        .expect("lines");
        if bad {
            assert_eq!(
                lines.iter().map(ToString::to_string).collect::<Vec<_>>(),
                [path_of(
                    " cannot be replayed: the judge cannot be started: illegal environment variable name"
                )]
            );
            assert_eq!(tree.calls(), 0);
        } else {
            assert!(lines.is_empty(), "{lines:?}");
            assert_eq!(tree.calls(), 1, "a valid name starts the judge");
        }
    }
}

fn fifo(path: &Path) {
    let name =
        std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).expect("a path without NUL");
    // SAFETY: `name` is a NUL-terminated path that outlives the call, which reads it alone.
    assert_eq!(
        unsafe { libc::mkfifo(name.as_ptr(), 0o600) },
        0,
        "the FIFO is made"
    );
}

fn within_a_minute(tree: Tree) -> Vec<String> {
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = send.send(lines_of(&tree));
    });
    receive
        .recv_timeout(Duration::from_secs(60))
        .expect("the replay returns within a minute")
}

#[test]
fn a_record_or_a_judge_s_receipt_that_is_a_fifo_is_refused_at_once() {
    let refused = "is a FIFO, a socket or a device, which the replay refuses";
    let tree = Tree::new("replay-fifo-run");
    fs::remove_file(tree.root().join(format!("chaos/runs/{RUN}/run.json"))).expect("removed");
    fifo(&tree.root().join(format!("chaos/runs/{RUN}/run.json")));
    let lines = within_a_minute(tree);
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(
        lines[0].ends_with("/run.json: is a FIFO, a socket or a device, which the copy refuses"),
        "{lines:?}"
    );
    assert_eq!(
        lines[1],
        format!("chaos/runs/{RUN}/run.json cannot be read: {refused}")
    );
    let tree = Tree::new("replay-fifo-receipt");
    tree.judge(COPY);
    fs::create_dir_all(tree.root().join(format!("chaos/receipts/{RUN}"))).expect("made");
    fifo(&tree.root().join(format!("chaos/receipts/{RUN}/{ROW}.json")));
    assert_eq!(
        within_a_minute(tree),
        [path_of(&format!(" cannot be replayed: {refused}"))]
    );
    let tree = Tree::new("replay-fifo-slot");
    tree.stored(&held());
    tree.judge("/usr/bin/mkfifo \"$5\"\n");
    assert_eq!(
        within_a_minute(tree),
        [path_of(&format!(
            " has no receipt of its judge to compare with on chaos/runs/{RUN}: {refused}; the judge exits 0 with ''"
        ))]
    );
    let tree = Tree::new("replay-fifo-project");
    fs::remove_file(tree.root().join("chaos/project.yaml")).expect("removed");
    fifo(&tree.root().join("chaos/project.yaml"));
    assert_eq!(
        within_a_minute(tree),
        [format!(
            "cannot read chaos/project.yaml, chaos/ledger.json or chaos/: chaos/project.yaml: {refused}"
        )]
    );
}

#[test]
fn a_scratch_parent_inside_the_tree_s_chaos_stops_the_replay_before_it_makes_an_entry() {
    let tree = Tree::new("replay-inside");
    tree.stored(&held());
    tree.judge(COPY);
    let inside = tree.root().join("chaos/scratch");
    fs::create_dir_all(&inside).expect("made");
    let alias = tree.path("alias");
    symlink(&inside, &alias).expect("linked");
    let watches = [Watch::of(&inside), Watch::of(&tree.root().join("chaos"))];
    for under in [inside.clone(), tree.root().join("chaos"), alias] {
        let stopped = replay(
            &tree.root(),
            &under,
            &tree.environ(),
            &Interrupt::new(),
            Path::new("python3"),
        );
        let Err(Stopped::Scratch(sentence)) = stopped else {
            panic!("{} gives {stopped:?}", under.display());
        };
        assert!(sentence.contains(": it lies inside "), "{sentence}");
        assert_eq!(
            fs::read_dir(&inside).expect("lists").count(),
            0,
            "no entry is made under {}",
            under.display()
        );
        assert_eq!(
            watches.each_ref().map(Watch::made),
            [Vec::<String>::new(), Vec::new()],
            "no entry was made under {} at any time",
            under.display()
        );
    }
    assert_eq!(tree.calls(), 0);
    let beside = Watch::of(&tree.under());
    assert_eq!(
        lines_of(&tree),
        Vec::<String>::new(),
        "a parent beside the tree replays"
    );
    assert_eq!(tree.calls(), 1);
    let made = beside.made();
    assert!(
        matches!(made.as_slice(), [name] if name.starts_with("chaos-replay-")),
        "the watch of a parent beside the tree records the scratch tree made and removed there: {made:?}"
    );
}

#[test]
fn a_judge_that_removes_its_own_scratch_tree_leaves_the_lines_and_the_runs() {
    let tree = Tree::new("replay-gone");
    tree.stored(&held());
    tree.judge(&format!("{GUARD}{REMOVES_ITSELF}"));
    tree.write(
        &format!("chaos/runs/{RUN}/run.json"),
        r#"{"system_build": "x"}"#,
    );
    let lines = lines_of(&tree);
    assert!(
        tree.path("log.gone").exists(),
        "the judge ran past its guard and found its scratch top's name free behind the removal"
    );
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert_eq!(
        lines[0],
        path_of(&format!(
            " has no receipt of its judge to compare with on chaos/runs/{RUN}: No such file or directory (os error 2); the judge exits 0 with ''"
        ))
    );
    assert!(lines[1].starts_with(&format!("chaos/runs/{RUN}/run.json has system_build 'x'")));
    assert_eq!(tree.scratch_trees(), Vec::<PathBuf>::new());
}

/// `GUARD` permits the stand-in to continue only when its physical working directory is a direct child
/// of `$UNDER` whose name starts with `chaos-replay-`; otherwise the stand-in exits with status 9.
const GUARD: &str = "here=$(/bin/pwd -P)\n\
case \"${here#\"$UNDER\"/}\" in */*) exit 9 ;; chaos-replay-*) ;; *) exit 9 ;; esac\n";

/// `TOP_GUARD` permits the stand-in to continue only when its physical working directory is
/// `$UNDER/top`; otherwise the stand-in exits with status 9.
const TOP_GUARD: &str = "[ \"$(/bin/pwd -P)\" = \"$UNDER/top\" ] || exit 9\n";

const REMOVES_ITSELF: &str =
    "top=$PWD\ncd /\n/bin/rm -rf \"$top\"\n[ -e \"$top\" ] || : > \"$REPLAY_LOG.gone\"\n";

const LOCKS_ITS_PARENT: &str = "/bin/cp chaos/stored.json \"$5\"\n/bin/chmod 500 \"$PWD/..\"\n";

const MOVES_ITSELF: &str = "top=$PWD\n/bin/mv \"$top\" \"$top.moved\" && /bin/ln -s \"$OTHER\" \"$top\" && /bin/chmod 500 \"${top%/*}\"\n";

const REMOVER: &str = "/usr/bin/stat -c '%a %u' . >> \"$REPLAY_LOG.tops\"\n\
if [ ! -e \"$REPLAY_LOG.removed\" ]; then\n\
  : > \"$REPLAY_LOG.removed\"; top=$PWD; was=$(/usr/bin/stat -c %i .); cd /; /bin/rm -rf \"$top\"\n\
  [ -e \"$top\" ] || : > \"$REPLAY_LOG.gone\"\n\
  for held in /proc/$PPID/fd/*; do\n\
    [ \"$(/usr/bin/readlink \"$held\" 2>/dev/null)\" = \"$top (deleted)\" ] && : > \"$REPLAY_LOG.held\"\n\
  done\n\
  if [ -n \"${PLANT-}\" ]; then\n\
    /bin/mkdir -m \"$PLANT\" \"$top\" && printf '%s\\n' \"$top\" > \"$REPLAY_LOG.planted\"\n\
    printf '%s %s\\n' \"$was\" \"$(/usr/bin/stat -c %i \"$top\")\" > \"$REPLAY_LOG.inodes\"\n\
  fi\n\
  exit 0\n\
fi\n\
/bin/cp \"$STORED\" \"$5\"\n";

fn planted_apart(tree: &Tree) {
    let inodes =
        fs::read_to_string(tree.path("log.inodes")).expect("the stand-in read both inodes");
    let (made, planted) = inodes
        .trim_end()
        .split_once(' ')
        .expect("two inode numbers");
    assert_ne!(
        made, planted,
        "the planted directory has another inode number than the top the replay made"
    );
}

fn removed_while_held(tree: &Tree) {
    assert!(
        tree.path("log.gone").exists(),
        "the first judge removed its scratch top"
    );
    assert!(
        tree.path("log.held").exists(),
        "the replaying process holds a descriptor on the removed top while the judge runs"
    );
}

fn removed_then(tree: &Tree, plant: Option<&str>) -> Result<Vec<String>, Stopped> {
    tree.stored(&held());
    tree.write(&format!("chaos/receipts/{RUN}-b/{ROW}.json"), &held());
    fs::write(tree.path("remover.sh"), format!("{GUARD}{REMOVER}")).expect("the judge is written");
    tree.ledger(&format!(
        r#"{{"id": "{ROW}", "judge": "../../remover.sh {ROW}"}}"#
    ));
    let mut environ = tree.environ();
    environ.push((
        "STORED".into(),
        tree.root().join("chaos/stored.json").into(),
    ));
    if let Some(mode) = plant {
        environ.push(("PLANT".into(), mode.into()));
    }
    replay_within(
        &tree.root(),
        &tree.under(),
        &environ,
        &Interrupt::new(),
        Path::new("python3"),
        JUDGE_WAIT,
    )
    .map(|lines| lines.iter().map(ToString::to_string).collect())
}

#[test]
fn a_scratch_top_that_a_judge_removed_is_made_again_with_mode_700_for_the_next_judge() {
    let tree = Tree::new("replay-top-again");
    let lines = removed_then(&tree, None).expect("lines");
    removed_while_held(&tree);
    assert_eq!(
        lines,
        [path_of(&format!(
            " has no receipt of its judge to compare with on chaos/runs/{RUN}: No such file or directory (os error 2); the judge exits 0 with ''"
        ))],
        "the receipt whose judge removed the tree is refused and the next one passes"
    );
    // SAFETY: `geteuid` takes no argument and cannot fail.
    let uid = unsafe { libc::geteuid() };
    let tops = fs::read_to_string(tree.path("log.tops")).expect("each judge read its directory");
    assert_eq!(
        tops.lines().collect::<Vec<_>>(),
        [format!("700 {uid}"), format!("700 {uid}")],
        "the next judge runs in a top of mode 0700 that the caller owns"
    );
    assert_eq!(tree.scratch_trees(), Vec::<PathBuf>::new());
}

#[test]
fn a_scratch_top_name_that_holds_another_directory_stops_the_replay_and_stays() {
    let tree = Tree::new("replay-top-taken");
    let stopped = removed_then(&tree, Some("755"));
    let planted =
        fs::read_to_string(tree.path("log.planted")).expect("the stand-in planted a directory");
    let planted = PathBuf::from(planted.trim_end());
    removed_while_held(&tree);
    planted_apart(&tree);
    assert_eq!(
        stopped,
        Err(Stopped::Scratch(format!(
            "the scratch tree {} holds another entry than the directory the replay made",
            planted.display()
        )))
    );
    let tops =
        fs::read_to_string(tree.path("log.tops")).expect("the first judge read its directory");
    assert_eq!(
        tops.lines().count(),
        1,
        "no judge starts in the planted directory: {tops}"
    );
    assert_eq!(tree.scratch_trees(), std::slice::from_ref(&planted));
    let status = fs::symlink_metadata(&planted).expect("the planted directory stands");
    assert!(status.is_dir());
    assert_eq!(status.permissions().mode() & 0o7777, 0o755);
    assert_eq!(fs::read_dir(&planted).expect("lists").count(), 0);
}

/// `$5` is the path the replay passes after `--receipt`.
const REPLACER: &str = "top=$PWD\n\
if [ -n \"${PLANT-}\" ]; then\n\
  was=$(/usr/bin/stat -c %i .)\n\
  cd / && /bin/rm -rf \"$top\" && /bin/mkdir -m \"$PLANT\" \"$top\" || exit 3\n\
  printf '%s %s\\n' \"$was\" \"$(/usr/bin/stat -c %i \"$top\")\" > \"$REPLAY_LOG.inodes\"\n\
fi\n\
/bin/mkdir -p \"$top/${5%/*}\" && /bin/cp \"$STORED\" \"$top/$5\"\n";

fn judged_under(tree: &Tree, plant: Option<&str>) -> (PathBuf, String) {
    tree.stored(&held());
    fs::write(tree.path("replacer.sh"), format!("{TOP_GUARD}{REPLACER}"))
        .expect("the judge is written");
    let rows =
        format!(r#"{{"scenarios": [{{"id": "{ROW}", "judge": "../../replacer.sh {ROW}"}}]}}"#);
    let ledger = Ledger::new(&json::parse(&rows).expect("the ledger parses")).expect("the rows");
    let scratch = tree.under().join("top");
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&scratch)
        .expect("the top is made");
    let top = Top::made(&scratch).expect("the top is read");
    let mut environ = tree.environ();
    environ.push((
        "STORED".into(),
        tree.root().join("chaos/stored.json").into(),
    ));
    if let Some(mode) = plant {
        environ.push(("PLANT".into(), mode.into()));
    }
    let interrupt = Interrupt::new();
    let judging = Judging {
        top: &top,
        environ: &environ,
        interrupt: &interrupt,
        limit: JUDGE_WAIT,
        ledger: &ledger,
        program: Path::new("python3"),
        sources: &|| Ok(()),
    };
    let stored = json::parse(&held()).expect("the receipt parses");
    let result = match receipt::replay(&judging, Path::new(&path_of("")), &stored) {
        Ok(lines) => format!(
            "lines {:?}",
            lines.iter().map(ToString::to_string).collect::<Vec<_>>()
        ),
        Err(failed) => in_words(failed),
    };
    (scratch, result)
}

#[test]
fn a_receipt_under_a_scratch_name_that_holds_another_directory_is_not_read() {
    let tree = Tree::new("replay-top-read");
    let (kept, result) = judged_under(&tree, None);
    assert_eq!(
        result, "lines []",
        "the receipt its judge wrote in the replay's own directory is read and equals the stored one"
    );
    fs::remove_dir_all(&kept).expect("the top is removed");
    let (planted, result) = judged_under(&tree, Some("755"));
    planted_apart(&tree);
    assert_eq!(
        result,
        format!(
            "stopped: the scratch tree {} holds another entry than the directory the replay made",
            planted.display()
        ),
        "an equal receipt under another directory of the same name is not credited"
    );
    let status = fs::symlink_metadata(&planted).expect("the planted directory stands");
    assert_eq!(status.permissions().mode() & 0o7777, 0o755);
    assert!(
        planted.join(path_of("")).is_file(),
        "the planted receipt stays"
    );
}

#[test]
fn a_scratch_tree_whose_open_fails_is_removed_and_a_recorded_signal_decides_ahead_of_its_sentence()
{
    for (foreign, filled, signal) in [
        (false, false, None),
        (false, false, Some(libc::SIGHUP)),
        (false, true, None),
        (true, false, None),
        (true, false, Some(libc::SIGHUP)),
    ] {
        let tree = Tree::new("replay-top-unopened");
        let scratch = tree.under().join("top");
        fs::create_dir(&scratch).expect("the top is made");
        if filled {
            fs::write(scratch.join("entry"), "kept").expect("the top gets an entry");
        }
        fs::set_permissions(&scratch, fs::Permissions::from_mode(0o700)).expect("set to 0700");
        let interrupt = Interrupt::new();
        if let Some(signal) = signal {
            interrupt.record(signal);
        }
        let error = std::io::Error::from_raw_os_error(libc::EMFILE);
        let sentence = if foreign {
            format!(
                "the scratch tree {} is not a directory owned by the effective user with no group or \
                 other bits, or its name was replaced",
                scratch.display()
            )
        } else {
            format!(
                "the scratch tree {} cannot be read: {error}",
                scratch.display()
            )
        };
        let unheld = if foreign {
            Unheld::Foreign
        } else {
            Unheld::Unopened(error)
        };
        let stopped = unopened(&scratch, &unheld, &interrupt);
        let expected = signal.map_or(Stopped::Scratch(sentence), |signal| {
            Stopped::Interrupted(Interrupted(signal))
        });
        assert_eq!(stopped, expected, "{foreign} {filled} {signal:?}");
        if filled {
            assert_eq!(
                fs::read(scratch.join("entry")).ok().as_deref(),
                Some(&b"kept"[..]),
                "the entry of a top that holds one stays as it was"
            );
        }
        let left = if foreign || filled {
            vec![scratch.clone()]
        } else {
            Vec::new()
        };
        assert_eq!(
            tree.scratch_trees(),
            left,
            "{foreign} {filled} {signal:?}: a directory of another owner and one that holds an entry \
             stay, and the replay's own empty top is removed"
        );
    }
}

const DESCRIPTOR_LIMIT_ROLE: &str = "KESTRIKE_CHAOS_REPLAY_DESCRIPTOR_LIMIT_ROLE";

fn descriptor_limit(soft: libc::rlim_t) -> libc::rlim_t {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` writes into `limit` and `setrlimit` reads it; `limit` outlives both calls.
    unsafe {
        assert_eq!(libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit), 0);
        let found = limit.rlim_cur;
        limit.rlim_cur = soft;
        assert_eq!(libc::setrlimit(libc::RLIMIT_NOFILE, &limit), 0);
        found
    }
}

#[test]
fn a_scratch_top_that_cannot_be_opened_at_the_descriptor_limit_is_removed() {
    use std::os::fd::AsRawFd;
    if let Some(arm) = std::env::var_os(DESCRIPTOR_LIMIT_ROLE) {
        let tree = Tree::new("replay-descriptor-limit");
        tree.stored(&held());
        tree.judge(COPY);
        let (root, under, environ) = (tree.root(), tree.under(), tree.environ());
        let lowest = fs::File::open("/dev/null").expect("the null device opens");
        let ceiling = libc::rlim_t::try_from(lowest.as_raw_fd()).expect("a descriptor") + 1;
        let found = (arm == "limited").then(|| descriptor_limit(ceiling));
        let result = replay(
            &root,
            &under,
            &environ,
            &Interrupt::new(),
            Path::new("python3"),
        );
        if let Some(found) = found {
            descriptor_limit(found);
        }
        let left = tree.scratch_trees();
        let refusal = std::io::Error::from_raw_os_error(libc::EMFILE).to_string();
        let code = match result {
            Err(Stopped::Scratch(sentence))
                if sentence.starts_with(&format!(
                    "the scratch tree {}/chaos-replay-",
                    under.display()
                )) && sentence.ends_with(&format!(" cannot be read: {refusal}"))
                    && tree.calls() == 0 =>
            {
                if left.is_empty() {
                    0
                } else {
                    5
                }
            }
            Ok(lines) if lines.is_empty() && tree.calls() == 1 && left.is_empty() => 4,
            _ => 3,
        };
        drop(tree);
        std::process::exit(code);
    }
    let name = module_path!()
        .split_once("::")
        .map_or("", |(_, rest)| rest)
        .to_owned()
        + "::a_scratch_top_that_cannot_be_opened_at_the_descriptor_limit_is_removed";
    let role = |arm: &str| {
        let output =
            std::process::Command::new(std::env::current_exe().expect("the test executable"))
                .args([name.as_str(), "--exact", "--test-threads=1"])
                .env(DESCRIPTOR_LIMIT_ROLE, arm)
                .stdin(std::process::Stdio::null())
                .output()
                .expect("the role runs");
        (
            output.status.code(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    };
    let (code, stderr) = role("limited");
    assert_eq!(
        code,
        Some(0),
        "the top that cannot be opened is removed, 5 where it stays: {stderr}"
    );
    let (code, stderr) = role("free");
    assert_eq!(
        code,
        Some(4),
        "the same tree with descriptors free is judged: {stderr}"
    );
}

#[test]
fn a_scratch_top_with_a_group_bit_is_refused_and_left_and_one_of_the_caller_is_held() {
    let tree = Tree::new("replay-top-owner");
    let (scratch, top) = held_top(&tree);
    assert_eq!(top.found(), Ok(true), "the caller's own directory is held");
    fs::set_permissions(&scratch, fs::Permissions::from_mode(0o750)).expect("set to 0750");
    assert!(
        matches!(Top::made(&scratch), Err(Unheld::Foreign)),
        "a directory with a group bit is refused"
    );
    let error = std::io::Error::from_raw_os_error(libc::EMFILE);
    let stopped = unopened(&scratch, &Unheld::Unopened(error), &Interrupt::new());
    assert!(matches!(stopped, Stopped::Scratch(_)), "{stopped:?}");
    assert!(
        scratch.is_dir(),
        "a directory whose mode is not the replay's is not removed by its name"
    );
}

fn stand_in_run(tree: &Tree, text: &str, directory: &Path) -> Option<i32> {
    let file = tree.path("stand-in.sh");
    fs::write(&file, text).expect("the stand-in is written");
    std::process::Command::new("/bin/sh")
        .arg(&file)
        .args([ROW, "--evidence", "e", "--receipt", "r"])
        .current_dir(directory)
        .env_clear()
        .envs(tree.environ())
        .env("STORED", tree.root().join("chaos/stored.json"))
        .env("PLANT", "755")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .expect("the stand-in runs")
        .code()
}

#[test]
fn a_stand_in_that_acts_by_its_working_directory_refuses_one_outside_its_scratch_top() {
    let tree = Tree::new("replay-stand-in-guard");
    tree.stored(&held());
    let stand_ins = [
        (format!("{GUARD}{REMOVER}"), "chaos-replay-a", true),
        (format!("{TOP_GUARD}{REPLACER}"), "top", true),
        (format!("{GUARD}{REMOVES_ITSELF}"), "chaos-replay-b", true),
        (
            format!("{GUARD}{LOCKS_ITS_PARENT}"),
            "chaos-replay-c",
            false,
        ),
        (format!("{GUARD}{MOVES_ITSELF}"), "chaos-replay-d", false),
    ];
    let mode = |path: &Path| {
        fs::metadata(path)
            .expect("the directory stands")
            .permissions()
            .mode()
            & 0o7777
    };
    let kept = |directory: &Path| fs::read_to_string(directory.join("sentinel")).ok();
    for fixture in [tree.path(""), tree.under()] {
        fs::set_permissions(&fixture, fs::Permissions::from_mode(0o700)).expect("set to 0700");
    }
    let parent = tree.path("");
    let before = mode(&parent);
    for (at, (text, name, removes)) in stand_ins.iter().enumerate() {
        let elsewhere = tree.path(&format!("elsewhere-{at}"));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&elsewhere)
            .expect("the unrelated directory is made");
        fs::set_permissions(&elsewhere, fs::Permissions::from_mode(0o700)).expect("set to 0700");
        fs::write(elsewhere.join("sentinel"), "kept").expect("the sentinel is written");
        assert_eq!(
            stand_in_run(&tree, text, &elsewhere),
            Some(9),
            "{at}: the stand-in refuses an unrelated directory"
        );
        assert_eq!(kept(&elsewhere).as_deref(), Some("kept"), "{at}");
        assert_eq!(fs::read_dir(&elsewhere).expect("lists").count(), 1, "{at}");
        let named = elsewhere.join(name);
        fs::create_dir(&named).expect("a directory of the expected name is made");
        fs::write(named.join("sentinel"), "kept").expect("the sentinel is written");
        assert_eq!(
            stand_in_run(&tree, text, &named),
            Some(9),
            "{at}: the stand-in refuses the expected name under another parent"
        );
        assert_eq!(kept(&named).as_deref(), Some("kept"), "{at}");
        assert_eq!(
            mode(&elsewhere),
            0o700,
            "{at}: the other parent keeps its mode"
        );
        assert_eq!(mode(&parent), before, "{at}: the parent keeps its mode");
        assert!(!tree.path("log.removed").exists(), "{at}");
        let expected = tree.under().join(name);
        fs::create_dir(&expected).expect("the expected directory is made");
        fs::write(expected.join("sentinel"), "kept").expect("the sentinel is written");
        let code = stand_in_run(&tree, text, &expected);
        if *removes {
            assert_eq!(code, Some(0), "{at}: the stand-in acts in its scratch top");
            assert_eq!(kept(&expected), None, "{at}: the sentinel is removed");
        } else {
            assert_eq!(mode(&tree.under()), 0o500, "{at}: the parent is locked");
            fs::set_permissions(tree.under(), fs::Permissions::from_mode(0o700))
                .expect("opened again");
        }
        for entry in tree.scratch_trees() {
            if entry.is_symlink() {
                fs::remove_file(&entry).expect("the link is removed");
            } else {
                fs::remove_dir_all(&entry).expect("the directory is removed");
            }
        }
        let _ = fs::remove_file(tree.path("log.removed"));
    }
}

fn in_words(failed: Failed) -> String {
    match failed {
        Failed::Scratch(sentence) => format!("stopped: {sentence}"),
        Failed::Reason(reason) => format!("refused: {reason}"),
        Failed::Interrupted(_) => "interrupted".to_owned(),
    }
}

fn held_top(tree: &Tree) -> (PathBuf, Top) {
    let scratch = tree.under().join("top");
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&scratch)
        .expect("the top is made");
    let top = Top::made(&scratch).expect("the top is opened");
    (scratch, top)
}

/// `taken` moves the top to the name `away` beside it and puts another directory under the top's name.
fn taken(tree: &Tree, scratch: &Path) -> PathBuf {
    let away = tree.under().join("away");
    fs::rename(scratch, &away).expect("the top moves away");
    fs::DirBuilder::new()
        .mode(0o755)
        .create(scratch)
        .expect("another directory takes the name");
    away
}

#[test]
fn another_entry_at_the_scratch_name_ahead_of_a_judge_s_start_stops_the_replay_with_no_judge() {
    for replaced in [false, true] {
        let tree = Tree::new("replay-top-ahead");
        tree.stored(&held());
        let (scratch, top) = held_top(&tree);
        fs::create_dir(scratch.join("chaos")).expect("the copy's directory is made");
        fs::write(scratch.join("chaos/judge.sh"), COPY).expect("the judge is written");
        fs::write(scratch.join("chaos/stored.json"), held()).expect("the receipt is written");
        if replaced {
            taken(&tree, &scratch);
        }
        let rows =
            format!(r#"{{"scenarios": [{{"id": "{ROW}", "judge": "chaos/judge.sh {ROW}"}}]}}"#);
        let ledger =
            Ledger::new(&json::parse(&rows).expect("the ledger parses")).expect("the rows");
        let environ = tree.environ();
        let interrupt = Interrupt::new();
        let judging = Judging {
            top: &top,
            environ: &environ,
            interrupt: &interrupt,
            limit: JUDGE_WAIT,
            ledger: &ledger,
            program: Path::new("python3"),
            sources: &|| Ok(()),
        };
        let stored = json::parse(&held()).expect("the receipt parses");
        let replayed = receipt::replay(&judging, Path::new(&path_of("")), &stored)
            .map(|lines| lines.iter().map(ToString::to_string).collect::<Vec<_>>())
            .map_err(in_words);
        if replaced {
            assert_eq!(
                replayed,
                Err(format!(
                    "stopped: the scratch tree {} holds another entry than the directory the replay made",
                    scratch.display()
                ))
            );
            assert_eq!(tree.calls(), 0, "no judge starts");
            assert_eq!(
                fs::read_dir(&scratch).expect("lists").count(),
                0,
                "the directory that took the top's name gains no entry"
            );
        } else {
            assert_eq!(replayed, Ok(Vec::new()));
            assert_eq!(
                tree.calls(),
                1,
                "the top under its own name starts its judge"
            );
        }
    }
}

#[test]
fn a_receipt_s_directories_are_made_beneath_the_held_top_and_never_at_its_name() {
    let tree = Tree::new("replay-top-below");
    let (scratch, top) = held_top(&tree);
    let below = Path::new("chaos/receipts/run");
    for _ in 0..2 {
        assert_eq!(top.below(below).map_err(in_words), Ok(()));
        assert!(scratch.join(below).is_dir());
    }
    fs::write(scratch.join("chaos/file"), "").expect("a file is written");
    assert_eq!(
        top.below(Path::new("chaos/file/run")).map_err(in_words),
        Err(format!(
            "refused: {}: Not a directory (os error 20)",
            scratch.join("chaos/file/run").display()
        )),
        "a file among the directories is the receipt's refusal"
    );
    let away = taken(&tree, &scratch);
    assert_eq!(
        top.below(Path::new("chaos/receipts/later"))
            .map_err(in_words),
        Ok(())
    );
    assert!(
        away.join("chaos/receipts/later").is_dir(),
        "the directories are made in the held top"
    );
    assert_eq!(
        fs::read_dir(&scratch).expect("lists").count(),
        0,
        "the directory that took the top's name gains no entry"
    );
    fs::remove_dir(&scratch).expect("the other directory is removed");
    fs::remove_dir_all(&away).expect("the top is removed");
    assert_eq!(
        top.below(below).map_err(in_words),
        Err(format!(
            "stopped: the scratch tree {} was removed while a receipt's directories were made",
            scratch.display()
        ))
    );
    assert_eq!(
        tree.scratch_trees(),
        Vec::<PathBuf>::new(),
        "no entry is made at the top's name"
    );
}

#[test]
fn a_judge_s_receipt_is_read_in_the_held_top_where_another_directory_took_its_name() {
    let tree = Tree::new("replay-top-read-held");
    let (scratch, top) = held_top(&tree);
    let receipt = PathBuf::from(path_of(""));
    let write = |directory: &Path, text: &str| {
        let path = directory.join(&receipt);
        fs::create_dir_all(path.parent().expect("a parent")).expect("the parent is made");
        fs::write(path, text).expect("the receipt is written");
    };
    write(&scratch, r#"{"wrote": "the judge"}"#);
    let own = json::parse(r#"{"wrote": "the judge"}"#).expect("parses");
    let other = json::parse(r#"{"wrote": "another"}"#).expect("parses");
    assert_eq!(top.written(&receipt), Ok(own.clone()));
    let away = taken(&tree, &scratch);
    write(&scratch, r#"{"wrote": "another"}"#);
    assert_eq!(
        receipt::read_json(&scratch.join(&receipt)),
        Ok(other),
        "the name gives the other directory's receipt"
    );
    assert_eq!(
        top.written(&receipt),
        Ok(own),
        "the held top gives the receipt its judge wrote"
    );
    assert_eq!(
        top.written(Path::new("../top").join(&receipt).as_path()),
        Err("invalid input parameter".to_owned()),
        "a path that leaves the held top is refused"
    );
    fs::remove_dir_all(&away).expect("the top is removed");
    assert_eq!(
        top.written(&receipt),
        Err("No such file or directory (os error 2)".to_owned()),
        "a removed top has no receipt, whatever stands under its name"
    );
}

#[test]
fn a_directory_is_the_replay_s_own_for_its_owner_alone_and_with_no_group_or_other_bit() {
    let tree = Tree::new("replay-top-own");
    let (scratch, _) = held_top(&tree);
    let status = fs::symlink_metadata(&scratch).expect("the top's status");
    let user = status.uid();
    assert!(owned_by(&status, user), "the caller's own top at mode 0700");
    assert!(
        !owned_by(&status, user.wrapping_add(1)),
        "the same directory is another user's for another id"
    );
    fs::set_permissions(&scratch, fs::Permissions::from_mode(0o710)).expect("set to 0710");
    let status = fs::symlink_metadata(&scratch).expect("the top's status");
    assert!(!owned_by(&status, user), "a group bit is refused");
}

#[test]
fn a_scratch_parent_that_group_or_others_can_write_is_refused_unless_it_is_sticky() {
    for (mode, refused) in [
        (0o777, true),
        (0o770, true),
        (0o702, true),
        (0o1777, false),
        (0o755, false),
    ] {
        let tree = Tree::new("replay-parent-exposed");
        tree.stored(&held());
        tree.judge(COPY);
        fs::set_permissions(tree.under(), fs::Permissions::from_mode(mode))
            .expect("the mode is set");
        let replayed = tree.replay();
        fs::set_permissions(tree.under(), fs::Permissions::from_mode(0o700)).expect("set to 0700");
        if refused {
            assert_eq!(
                replayed,
                Err(Stopped::Scratch(format!(
                    "the scratch tree cannot be made under {}: group or others can write it and it \
                     has no sticky bit",
                    tree.under().display()
                ))),
                "{mode:o}"
            );
            assert_eq!(tree.calls(), 0, "{mode:o}: no judge starts");
        } else {
            assert_eq!(replayed, Ok(Vec::new()), "{mode:o}");
            assert_eq!(tree.calls(), 1, "{mode:o}: the judge runs");
        }
        assert_eq!(tree.scratch_trees(), Vec::<PathBuf>::new(), "{mode:o}");
    }
}

#[test]
fn a_scratch_parent_of_another_account_than_the_user_and_root_is_refused() {
    let tree = Tree::new("replay-parent-owner");
    let status = fs::metadata(tree.under()).expect("the parent's status");
    let user = status.uid();
    assert_eq!(
        exposed(&status, user),
        None,
        "the caller's own parent passes"
    );
    let root = fs::metadata("/").expect("the root's status");
    if root.uid() == 0 && root.mode() & 0o022 == 0 {
        assert_eq!(exposed(&root, user), None, "a parent of root's passes");
    } else {
        eprintln!("the arm of root's parent is passed over: / is not root's own with no write bit");
    }
    if user == 0 {
        eprintln!("the arm of another account is passed over: the case's directory is root's");
        return;
    }
    assert_eq!(
        exposed(&status, user.wrapping_add(1)),
        Some("it belongs to another account than the effective user and root"),
        "the same parent is another account's for another user"
    );
}

#[test]
fn a_judge_starts_in_the_held_top_where_another_directory_took_its_name() {
    for replaced in [false, true] {
        let tree = Tree::new("replay-top-start");
        let (scratch, top) = held_top(&tree);
        fs::write(scratch.join("judge.sh"), "pwd -P > \"$REPLAY_LOG.where\"\n")
            .expect("the judge is written");
        let place = if replaced {
            taken(&tree, &scratch)
        } else {
            scratch.clone()
        };
        let ledger = Ledger::new(&json::parse("{}").expect("the ledger parses")).expect("no rows");
        let environ = tree.environ();
        let interrupt = Interrupt::new();
        let judging = Judging {
            top: &top,
            environ: &environ,
            interrupt: &interrupt,
            limit: JUDGE_WAIT,
            ledger: &ledger,
            program: Path::new("python3"),
            sources: &|| Ok(()),
        };
        let arguments = [".", "judge.sh"].map(OsString::from);
        let output = receipt::started(&judging, &arguments)
            .map_err(in_words)
            .expect("the judge runs");
        assert!(output.status.success(), "{replaced}: {output:?}");
        let ran = fs::read_to_string(tree.path("log.where")).expect("the judge wrote its place");
        assert_eq!(
            Path::new(ran.trim_end()),
            fs::canonicalize(&place).expect("the held top resolves"),
            "{replaced}: the judge runs in the held top"
        );
        if replaced {
            assert_eq!(
                fs::read_dir(&scratch).expect("lists").count(),
                0,
                "the directory that took the top's name gains no entry"
            );
        }
    }
}

#[test]
fn a_locked_directory_of_the_scratch_tree_is_opened_and_removed_and_a_locked_parent_stops() {
    let tree = Tree::new("replay-locked");
    tree.stored(&held());
    tree.judge(&format!(
        "{GUARD}{COPY}/bin/mkdir locked && printf x > locked/file && /bin/chmod 500 locked\n\
         /usr/bin/stat -c '%a %n' \"$PWD/locked\" \"$PWD/locked/file\" > \"$REPLAY_LOG.locked\"\n"
    ));
    assert_eq!(lines_of(&tree), Vec::<String>::new());
    let locked = fs::read_to_string(tree.path("log.locked")).expect("the judge read its directory");
    let entries: Vec<(&str, &str)> = locked
        .lines()
        .filter_map(|line| line.split_once(' '))
        .collect();
    let [("500", directory), (_, file)] = entries.as_slice() else {
        panic!("the judge left a directory of mode 500 that holds a file: {locked}");
    };
    assert!(
        Path::new(directory).starts_with(tree.under()) && Path::new(file).starts_with(directory),
        "the locked directory stood in the scratch tree: {locked}"
    );
    assert!(!Path::new(directory).exists(), "{directory} is removed");
    assert_eq!(
        tree.scratch_trees(),
        Vec::<PathBuf>::new(),
        "the locked tree is removed"
    );
    let tree = Tree::new("replay-locked-parent");
    tree.stored(&held());
    tree.judge(&format!("{GUARD}{LOCKS_ITS_PARENT}"));
    let stopped = tree.replay();
    fs::set_permissions(tree.under(), fs::Permissions::from_mode(0o700)).expect("opened again");
    if rooted() {
        eprintln!("the locked parent is passed over: root removes under a locked directory");
        return;
    }
    let trees = tree.scratch_trees();
    assert_eq!(trees.len(), 1, "{trees:?}");
    assert_eq!(
        stopped,
        Err(Stopped::Scratch(format!(
            "the scratch tree {} cannot be removed: Permission denied (os error 13)",
            trees[0].display()
        )))
    );
}

#[test]
fn the_repair_behind_a_denied_removal_leaves_a_link_at_the_scratch_tree_s_name_alone() {
    let tree = Tree::new("replay-link-repair");
    tree.stored(&held());
    let other = tree.path("other");
    let inner = other.join("inner");
    fs::create_dir_all(&inner).expect("made");
    fs::set_permissions(&inner, fs::Permissions::from_mode(0o750)).expect("set");
    fs::set_permissions(&other, fs::Permissions::from_mode(0o755)).expect("set");
    tree.judge(&format!("{GUARD}{MOVES_ITSELF}"));
    let stopped = tree.replay();
    fs::set_permissions(tree.under(), fs::Permissions::from_mode(0o700)).expect("opened again");
    if rooted() {
        eprintln!("the link's repair is passed over: root removes under a locked parent");
        return;
    }
    let links: Vec<PathBuf> = tree
        .scratch_trees()
        .into_iter()
        .filter(|path| path.is_symlink())
        .collect();
    assert_eq!(links.len(), 1, "{links:?}");
    assert_eq!(
        fs::read_link(&links[0]).expect("the link reads"),
        other,
        "the judge's link stands at the scratch tree's name"
    );
    assert_eq!(
        stopped,
        Err(Stopped::Scratch(format!(
            "the scratch tree {} holds another entry than the directory the replay made",
            links[0].display()
        )))
    );
    let mode = |path: &Path| fs::metadata(path).expect("the status").permissions().mode() & 0o7777;
    assert_eq!(
        (mode(&other), mode(&inner)),
        (0o755, 0o750),
        "the linked directory and the one below it keep their modes"
    );
}

#[test]
fn a_signal_recorded_at_the_call_of_a_tree_that_starts_no_judge_returns_the_interruption() {
    for recorded in [false, true] {
        let tree = Tree::new("replay-no-judge-signal");
        tree.write(&format!("chaos/receipts/fences/{ROW}.json"), &held());
        tree.write(
            &format!("chaos/runs/{RUN}/run.json"),
            r#"{"system_build": "x"}"#,
        );
        let interrupt = Interrupt::new();
        if recorded {
            interrupt.record(libc::SIGTERM);
        }
        let replayed = tree.replay_within(JUDGE_WAIT, &interrupt);
        if recorded {
            assert_eq!(
                replayed,
                Err(Stopped::Interrupted(Interrupted(libc::SIGTERM)))
            );
        } else {
            assert_eq!(replayed.map(|lines| lines.len()), Ok(1), "the run's line");
        }
        assert_eq!(tree.calls(), 0);
        assert_eq!(tree.scratch_trees(), Vec::<PathBuf>::new());
    }
}

#[test]
fn the_copy_reaches_below_the_top_of_chaos_with_links_modes_and_nested_receipts() {
    for whole in [true, false] {
        let tree = Tree::new("replay-nested");
        tree.stored(&held());
        tree.ledger(&format!(
            r#"{{"id": "{ROW}", "judge": "chaos/judges/core/judge.sh {ROW}"}}"#
        ));
        tree.write(
            "chaos/judges/core/judge.sh",
            &format!(
                "[ -f chaos/tests/receipts/kept ] || exit 4\n\
                 [ \"$(/usr/bin/readlink chaos/judges/core/link)\" = ../payload ] || exit 5\n\
                 [ -L chaos/judges/core/link ] || exit 5\n\
                 [ \"$(/usr/bin/stat -c %a chaos/judges/payload)\" = 750 ] || exit 6\n\
                 [ \"$(/bin/cat \"$3/payload\")\" = p ] || exit 7\n\
                 [ ! -e \"$5\" ] || exit 8\n\
                 {COPY}"
            ),
        );
        tree.write("chaos/tests/receipts/kept", "k");
        tree.write("chaos/judges/payload", "q");
        fs::set_permissions(
            tree.root().join("chaos/judges/payload"),
            fs::Permissions::from_mode(0o750),
        )
        .expect("the mode is set");
        symlink("../payload", tree.root().join("chaos/judges/core/link")).expect("linked");
        if whole {
            tree.write(&format!("chaos/runs/{RUN}/payload"), "p");
        }
        let lines = lines_of(&tree);
        assert_eq!(tree.calls(), 1, "the nested judge ran");
        if whole {
            assert_eq!(lines, Vec::<String>::new());
        } else {
            assert_eq!(lines.len(), 2, "{lines:?}");
            assert!(
                lines[0].ends_with(&format!(
                    ": its judge exits 7 and gives no verdict on chaos/runs/{RUN}"
                )),
                "{lines:?}"
            );
            assert!(lines[1].contains("; the judge exits 7 with "), "{lines:?}");
        }
    }
}

#[test]
fn a_ledger_s_invariants_rows_give_judges_and_rules_and_a_later_equal_id_replaces_them() {
    let tree = Tree::new("replay-invariants");
    tree.write(
        "chaos/ledger.json",
        r#"{"invariants": [{"id": "inv", "judge": "chaos/judge.sh inv", "control": {"expect": "inv rule"}}]}"#,
    );
    tree.stored(
        &receipt(BUILD, "broken", "the inv rule")
            .replace(&format!("\"row\": \"{ROW}\""), "\"row\": \"inv\""),
    );
    tree.judge(&format!("{COPY}exit 1\n"));
    assert_eq!(lines_of(&tree), Vec::<String>::new());
    assert!(
        tree.log().contains("<chaos/judge.sh> <inv>"),
        "{}",
        tree.log()
    );
    let tree = Tree::new("replay-later-row");
    tree.write(
        "chaos/ledger.json",
        &format!(
            r#"{{"invariants": [{{"id": "{ROW}", "judge": "chaos/other.sh {ROW}", "control": {{"expect": "first"}}}}], "scenarios": [{{"id": "{ROW}", "judge": "chaos/judge.sh {ROW}", "control": {{"expect": "second"}}}}]}}"#
        ),
    );
    tree.stored(&receipt(BUILD, "broken", "the second rule"));
    tree.judge(&format!("{COPY}exit 1\n"));
    assert_eq!(lines_of(&tree), Vec::<String>::new());
    assert!(
        tree.log().contains(&format!("<chaos/judge.sh> <{ROW}>")),
        "{}",
        tree.log()
    );
    let tree = Tree::new("replay-typed-id");
    tree.write(
        "chaos/ledger.json",
        r#"{"invariants": [{"id": 1, "judge": "chaos/judge.sh one"}]}"#,
    );
    tree.stored(&held().replace(&format!("\"row\": \"{ROW}\""), "\"row\": 1.0"));
    tree.judge(COPY);
    assert_eq!(
        lines_of(&tree),
        Vec::<String>::new(),
        "the id 1.0 finds the row 1"
    );
    assert_eq!(tree.calls(), 1);
}

#[test]
fn the_comparison_counts_every_field_but_the_judging_s_time_and_interpreter() {
    let tree = Tree::new("replay-fields");
    let stored = held()
        .replace(
            "\"mode\": \"live\"",
            r#""judged": "a", "figure": {"a": 1, "b": [1.0, true]}, "mode": "live""#,
        )
        .replace("\"run_id\"", r#""started": "a", "run_id""#);
    let written = held()
        .replace(
            "\"mode\": \"live\"",
            r#""judged": "b", "figure": {"b": [1, 1], "a": 1.0}, "mode": "live""#,
        )
        .replace("\"run_id\"", r#""started": "b", "run_id""#)
        .replace("2026-11-24T10:27:34Z", "2000-01-01T00:00:00Z")
        .replace("3.9.25", "0")
        .replacen('{', r#"{"extra": 1, "#, 1);
    tree.stored(&stored);
    tree.write("chaos/stored.json", &written);
    tree.judge(COPY);
    assert_eq!(
        lines_of(&tree),
        [path_of(&format!(
            " differs in extra, key.judged, run.started from the receipt its judge writes on chaos/runs/{RUN}; the judge exits 0 with ''"
        ))]
    );
    let tree = Tree::new("replay-nested-fields");
    let nested = |leaf: &str| {
        held().replace(
            "\"mode\": \"live\"",
            &format!(r#""figure": {{"a": {{"b": {leaf}, "c": 2}}}}, "mode": "live""#),
        )
    };
    tree.stored(&nested("1"));
    tree.write("chaos/stored.json", &nested("3"));
    tree.judge(COPY);
    assert_eq!(
        lines_of(&tree),
        [path_of(&format!(
            " differs in key.figure from the receipt its judge writes on chaos/runs/{RUN}; the judge exits 0 with ''"
        ))],
        "two nested objects that differ in one leaf differ"
    );
}

#[test]
fn the_out_of_scope_list_is_found_as_its_pattern_finds_it() {
    let rows = [
        ("x: 1\nout_of_scope:\n  - a\n", true),
        ("out_of_scope: \t\n\n  # c\n\t- a\n", true),
        ("out_of_scope:\n \n  - a", true),
        ("out_of_scope:\r\n  - a\r\n", true),
        ("out_of_scope:\n- a\n", false),
        ("out_of_scope:\n  -a\n", false),
        ("out_of_scope:\n  - \n", false),
        ("  out_of_scope:\n  - a\n", false),
        ("out_of_scope:\n  # c", false),
        ("out_of_scope:\nx:\n  - y\n", false),
        ("out_of_scope:\n  - \u{1c}\n", false),
    ];
    for (project, listed) in rows {
        let tree = Tree::new("replay-project");
        tree.write("chaos/project.yaml", project);
        let expected: Vec<String> = if listed {
            Vec::new()
        } else {
            vec!["chaos/project.yaml has no out_of_scope list or an empty one".to_owned()]
        };
        assert_eq!(lines_of(&tree), expected, "{project:?}");
    }
}

#[test]
fn a_build_of_63_or_65_digits_is_refused_and_one_of_64_passes() {
    for (digits, refused) in [(63, true), (64, false), (65, true)] {
        let build = "a".repeat(digits);
        let tree = Tree::new("replay-build-length");
        tree.write(
            &format!("chaos/runs/{RUN}/run.json"),
            &format!(r#"{{"system_build": "{build}"}}"#),
        );
        assert_eq!(
            lines_of(&tree).len(),
            usize::from(refused),
            "{digits} digits"
        );
    }
}

#[test]
fn a_run_id_joins_the_runs_directory_as_a_pure_posix_path() {
    let rows = [
        ("/abs/x", "/abs/x"),
        ("//two/x", "//two/x"),
        ("///three/x", "/three/x"),
        ("a//b/./c/", "chaos/runs/a/b/c"),
        ("..//../x", "chaos/runs/../../x"),
        ("", "chaos/runs"),
        (".", "chaos/runs"),
        ("a/..", "chaos/runs/a/.."),
    ];
    for (run_id, word) in rows {
        let tree = Tree::new("replay-run-id");
        tree.stored(&held().replace(
            &format!("\"run_id\": \"{RUN}\""),
            &format!("\"run_id\": \"{run_id}\""),
        ));
        tree.judge(COPY);
        let _ = lines_of(&tree);
        assert!(
            tree.log()
                .contains(&format!("<--evidence> <{word}> <--receipt>")),
            "{run_id:?}: {}",
            tree.log()
        );
    }
}

#[test]
fn a_judge_s_output_is_read_as_text_with_its_newlines_and_its_error_tail() {
    let tree = Tree::new("replay-tail");
    tree.stored(&held());
    let accents = "\u{e9}".repeat(299);
    tree.judge(&format!("printf 'A{accents}Z\\034\\n' >&2\n"));
    assert_eq!(
        lines_of(&tree),
        [path_of(&format!(
            " has no receipt of its judge to compare with on chaos/runs/{RUN}: No such file or directory (os error 2); the judge exits 0 with '{accents}Z'"
        ))]
    );
    let tree = Tree::new("replay-newlines");
    tree.stored(&held());
    tree.write("chaos/stored.json", &receipt(BUILD, "held", "another"));
    tree.judge(&format!("{COPY}printf 'a\\r\\nb\\rc'\n"));
    assert_eq!(
        lines_of(&tree),
        [path_of(&format!(
            " differs in key.detail from the receipt its judge writes on chaos/runs/{RUN}; the judge exits 0 with 'a\\nb\\nc'"
        ))]
    );
    let tree = Tree::new("replay-bytes");
    tree.stored(&held());
    tree.judge(&format!("{COPY}printf '\\377'\n"));
    assert_eq!(
        lines_of(&tree),
        [path_of(
            " cannot be replayed: the judge's standard output is not UTF-8"
        )]
    );
}

#[test]
fn every_refusal_of_a_receipt_stands_in_its_order_behind_the_project_s() {
    let tree = Tree::new("replay-full-order");
    tree.write("chaos/project.yaml", "out_of_scope: []\n");
    tree.ledger(&format!(
        r#"{{"id": "{ROW}", "judge": "chaos/judge.sh {ROW}", "control": {{"expect": "rule"}}}}"#
    ));
    for run in ["a", "a-b"] {
        tree.write(
            &format!("chaos/receipts/{run}/{ROW}.json"),
            &receipt("x", "broken", "d1"),
        );
    }
    tree.write("chaos/written.json", &receipt("x", "broken", "d2"));
    tree.judge("case \"$5\" in */a/*) /bin/cp chaos/written.json \"$5\";; esac\nexit 3\n");
    tree.write(&format!("chaos/runs/{RUN}/run.json"), "{}");
    let lines = lines_of(&tree);
    let receipt_at = |run: &str| format!("chaos/receipts/{run}/{ROW}.json");
    let expected = [
        "chaos/project.yaml has no out_of_scope list or an empty one".to_owned(),
        format!(
            "{} has system_build 'x', not 64 lowercase hexadecimal digits",
            receipt_at("a")
        ),
        format!(
            "{}: its judge exits 3 and gives no verdict on chaos/runs/{RUN}",
            receipt_at("a")
        ),
        format!(
            "{} differs in key.detail from the receipt its judge writes on chaos/runs/{RUN}; the judge exits 3 with ''",
            receipt_at("a")
        ),
        format!(
            "{}: its judge exits 3 and writes the outcome 'broken' on chaos/runs/{RUN}, which is not the outcome of that exit",
            receipt_at("a")
        ),
        format!(
            "{} is broken and its detail holds no rule text the row expects of a control: 'rule'",
            receipt_at("a")
        ),
        format!(
            "{} has system_build 'x', not 64 lowercase hexadecimal digits",
            receipt_at("a-b")
        ),
        format!(
            "{}: its judge exits 3 and gives no verdict on chaos/runs/{RUN}",
            receipt_at("a-b")
        ),
        format!(
            "{} has no receipt of its judge to compare with on chaos/runs/{RUN}: No such file or directory (os error 2); the judge exits 3 with ''",
            receipt_at("a-b")
        ),
        format!(
            "chaos/runs/{RUN}/run.json has system_build None, not 64 lowercase hexadecimal digits"
        ),
    ];
    assert_eq!(lines, expected);
}

#[test]
fn a_directory_497_levels_below_chaos_ends_the_copy_and_one_at_496_is_copied() {
    for (depth, copied) in [(496, true), (497, false)] {
        let tree = Tree::new("replay-depth");
        tree.stored(&held());
        tree.judge(&format!(
            "{COPY}if [ -d \"$(/bin/cat chaos/deep)\" ]; then : > \"$REPLAY_LOG.deep\"; fi\n"
        ));
        let mut deep = tree.root().join("chaos");
        let mut relative = PathBuf::from("chaos");
        for _ in 0..depth {
            deep.push("d");
            relative.push("d");
        }
        fs::create_dir_all(&deep).expect("the deep tree is made");
        tree.write("chaos/deep", &relative.display().to_string());
        let lines = lines_of(&tree);
        if copied {
            assert_eq!(lines, Vec::<String>::new());
            assert_eq!(tree.calls(), 1);
            assert!(
                tree.path("log.deep").exists(),
                "the directory 496 levels below chaos/ stands in the scratch tree"
            );
        } else {
            assert_eq!(lines.len(), 1, "{lines:?}");
            assert!(
                lines[0]
                    .starts_with("cannot read chaos/project.yaml, chaos/ledger.json or chaos/: ")
                    && lines[0].ends_with(
                        ": lies 497 directory levels below chaos/ or deeper, which the copy refuses"
                    ),
                "{lines:?}"
            );
            assert_eq!(tree.calls(), 0);
        }
        assert_eq!(tree.scratch_trees(), Vec::<PathBuf>::new());
    }
}

const CLOSED_STDIN_ROLE: &str = "KESTRIKE_CHAOS_REPLAY_CLOSED_STDIN_ROLE";
const CLOSED_STDIN_WORD: &str = "closed-stdin-role-judged";

#[test]
fn a_judge_reads_the_null_device_where_the_caller_s_standard_input_is_closed() {
    if started_again(CLOSED_STDIN_ROLE).is_some() {
        let tree = Tree::new("replay-closed-stdin");
        tree.stored(&held());
        tree.judge(COPY);
        // SAFETY: the role's process owns descriptor 0 and reads nothing from it after the close.
        let closed = unsafe { libc::close(0) };
        let lines = lines_of(&tree);
        let log = tree.log();
        let stdin = log.lines().find_map(|line| line.strip_prefix("stdin "));
        let flags = log
            .lines()
            .find_map(|line| line.strip_prefix("flags "))
            .and_then(|flags| u32::from_str_radix(flags, 8).ok());
        let good = closed == 0
            && lines.is_empty()
            && stdin == Some("/dev/null")
            && flags.is_some_and(|flags| flags & 0o3 == 0o2);
        drop(tree);
        if good {
            let mut out = std::io::stdout();
            let _ =
                std::io::Write::write_all(&mut out, format!("{CLOSED_STDIN_WORD}\n").as_bytes());
            let _ = std::io::Write::flush(&mut out);
        }
        std::process::exit(if good { 0 } else { 3 });
    }
    let name = module_path!()
        .split_once("::")
        .map_or("", |(_, rest)| rest)
        .to_owned()
        + "::a_judge_reads_the_null_device_where_the_caller_s_standard_input_is_closed";
    let mut command =
        std::process::Command::new(std::env::current_exe().expect("the test executable"));
    command
        .args([name.as_str(), "--exact", "--test-threads=1"])
        .stdin(std::process::Stdio::null());
    let start = Start::of(&mut command, CLOSED_STDIN_ROLE);
    let output = command.output().expect("the role runs");
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .any(|line| line.ends_with(CLOSED_STDIN_WORD)),
        "the role ran the case: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    start.expect_taken();
}

const DESCRIPTORS_ROLE: &str = "KESTRIKE_CHAOS_REPLAY_DESCRIPTORS_ROLE";
const DESCRIPTORS_LEAK: &str = "KESTRIKE_CHAOS_REPLAY_DESCRIPTORS_LEAK";

/// The stand-in replaces itself with a listing of its own descriptors, one number to a line in
/// `$REPLAY_LOG.fds`. The listing holds the descriptors the stand-in started with and the one the
/// listing opens on the directory, which takes the lowest free number.
const LISTS_DESCRIPTORS: &str = "#!/bin/sh\nexec /bin/ls /proc/self/fd > \"$REPLAY_LOG.fds\"\n";

/// `inheritable` returns the process's descriptor numbers whose flags omit `FD_CLOEXEC`.
fn inheritable() -> std::collections::BTreeSet<i32> {
    fs::read_dir("/proc/self/fd")
        .expect("the descriptors list")
        .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
        .filter(|&number| {
            // SAFETY: `fcntl` with `F_GETFD` takes the descriptor by value and reads its flags.
            let flags = unsafe { libc::fcntl(number, libc::F_GETFD) };
            flags >= 0 && flags & libc::FD_CLOEXEC == 0
        })
        .collect()
}

/// A judge starts with the three standard descriptors and those the caller's own start left
/// inheritable. Each arm runs in a separate process to isolate its descriptor table from other cases.
/// The control arm opens one inheritable descriptor after recording the expected descriptor numbers.
/// The listing includes the extra descriptor, and the arm reports it with exit 4.
#[test]
fn a_judge_starts_with_the_standard_descriptors_and_none_of_the_replay_s() {
    if started_again(DESCRIPTORS_ROLE).is_some() {
        let leaky = std::env::var_os(DESCRIPTORS_LEAK).is_some();
        let tree = Tree::new("replay-descriptors");
        tree.stored(&held());
        tree.judge(COPY);
        crate::fixtures::tests::script(&tree.path("bin/python3"), LISTS_DESCRIPTORS);
        let mut expected = inheritable();
        expected.extend([0, 1, 2]);
        // SAFETY: `dup` takes a descriptor by value; its result has no `FD_CLOEXEC`.
        let leaked = leaky.then(|| unsafe { libc::dup(0) });
        let _ = tree.replay();
        let listing = marker(&tree.path("log.fds")).unwrap_or_default();
        let listed: Option<std::collections::BTreeSet<i32>> = String::from_utf8_lossy(&listing)
            .lines()
            .map(|line| line.parse().ok())
            .collect();
        let Some(listed) = listed.filter(|listed| !listed.is_empty()) else {
            drop(tree);
            std::process::exit(5);
        };
        let more: Vec<i32> = listed.difference(&expected).copied().collect();
        let lowest_free = |held: &std::collections::BTreeSet<i32>| {
            (0..)
                .find(|number| !held.contains(number))
                .expect("a free number")
        };
        let code = match (more.as_slice(), leaked) {
            _ if !expected.is_subset(&listed) => 3,
            ([own], None) if *own == lowest_free(&expected) => 0,
            ([first, second], Some(leaked)) if [*first, *second].contains(&leaked) => 4,
            _ => 3,
        };
        drop(tree);
        std::process::exit(code);
    }
    let name = module_path!()
        .split_once("::")
        .map_or("", |(_, rest)| rest)
        .to_owned()
        + "::a_judge_starts_with_the_standard_descriptors_and_none_of_the_replay_s";
    for (leaky, code) in [(false, 0), (true, 4)] {
        let mut command =
            std::process::Command::new(std::env::current_exe().expect("the test executable"));
        command
            .args([name.as_str(), "--exact", "--test-threads=1"])
            .stdin(std::process::Stdio::null());
        if leaky {
            command.env(DESCRIPTORS_LEAK, "1");
        } else {
            command.env_remove(DESCRIPTORS_LEAK);
        }
        let start = Start::of(&mut command, DESCRIPTORS_ROLE);
        let output = command.output().expect("the role runs");
        assert_eq!(
            output.status.code(),
            Some(code),
            "leaky {leaky}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        start.expect_taken();
    }
}

#[test]
fn opened_at_opens_each_set_of_flags_its_callers_pass() {
    use std::os::fd::AsFd;
    let scratch = Scratch::new("opened-at-flags");
    let top = &scratch.0;
    fs::create_dir(top.join("dir")).expect("the directory is made");
    fs::write(top.join("file"), b"x").expect("the file is written");
    let parent = fs::File::open(top).expect("the top opens");
    for (entry, flags) in [
        (c"file", libc::O_RDONLY | libc::O_NONBLOCK | libc::O_NOCTTY),
        (c"dir", libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW),
        (
            c"dir",
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_DIRECTORY,
        ),
        (
            c"file",
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK,
        ),
        (c"dir", libc::O_DIRECTORY),
    ] {
        let opened = super::opened_at(parent.as_fd(), entry, flags);
        assert!(opened.is_ok(), "{entry:?} with {flags:#o}: {opened:?}");
    }
}

#[test]
fn opened_at_refuses_a_creation_and_opens_nothing() {
    use std::os::fd::AsFd;
    let scratch = Scratch::new("opened-at-creation");
    let top = &scratch.0;
    let parent = fs::File::open(top).expect("the top opens");
    for (entry, flags) in [
        (c"new", libc::O_CREAT | libc::O_RDONLY),
        (c"new", libc::O_CREAT | libc::O_WRONLY | libc::O_EXCL),
        (c".", libc::O_TMPFILE | libc::O_RDWR),
        (c".", libc::O_TMPFILE | libc::O_WRONLY),
    ] {
        let refused = super::opened_at(parent.as_fd(), entry, flags)
            .expect_err("the guard refuses the flags");
        assert_eq!(
            (refused.kind(), refused.raw_os_error()),
            (std::io::ErrorKind::InvalidInput, None),
            "{entry:?} with {flags:#o}"
        );
        assert!(names_in(top).is_empty(), "{flags:#o} makes no entry");
        assert_eq!(held_beneath(top), 1, "{flags:#o} opens no descriptor");
    }
    let made = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(top.join("new"))
        .expect("the control makes the entry");
    assert_eq!(names_in(top), ["new"], "the control's entry is seen");
    assert_eq!(held_beneath(top), 2, "the control's descriptor is seen");
    drop(made);
}
