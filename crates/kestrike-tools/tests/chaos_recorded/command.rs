//! For each row of four `*_command_recorded.json` files, the replay starts the built tool that took
//! the row's script's place as `bash scripts/tool.sh <tool> <the row's arguments>` from the top of
//! the row's tree, the directory the script started in, and compares standard output, standard
//! error, the exit status and the state of the tree after the start. The kind of each entry outside
//! the top-level `.git`, each file's bytes and each link's target are the only entry properties the
//! replay compares.
//!
//! The tree holds a copy of the checkout's `scripts/tool.sh`, a workflow file that pins a
//! toolchain, and a link to the tools binary Cargo built for this test executable at the path the
//! launcher starts. The copied launcher treats the tree as the checkout root. `rustup` and the
//! toolchain's `cargo` and `rustc` are stand-ins in a directory beside the tree. The stand-in
//! `rustup` stands alone in a directory that comes first on `PATH`, ahead of a `rustup` the host
//! holds. The
//! other variables are the recorder's and the row's.
//!
//! The replay compares tool output with the script's recorded output under three rules. The
//! tool's name stands where the script names its own file: after `usage: `, at the start of a line
//! ahead of `: `, and for `python3 -I -B` with the script's path in a judge's start line. The
//! replay compares each usage block word for word: the `usage: ` line and the indented lines that
//! follow it. The argument reader indents and wraps the block by the program name's length, and
//! the library replays of this directory compare the wrapping byte for byte under the script's
//! name. A judge's receipt names the tool, the digest of the judges' directory, the package's
//! version and the time of the start in the four members `judges::receipt` gives.
//!
//! A row of `chaos/harness/run_scenario.py` starts on a ledger whose `judge` members name the judge
//! tools where the recorded ledger names the judge scripts: the harness tool starts a judge by its
//! tool name. `harness_stop_command_recorded.json` records whole runs that require a delegated
//! cgroup from the user's service manager; the replay starts tools for rows in the four files
//! listed in `FILES`.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::symlink;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::json::Object;
use kestrike_tools::tools;

use super::judges::{now, receipt};
use super::support::{
    Document, Outcome, Part, Tree, document, items_of, object, rules, snapshot, string, text_of,
    top, with_exit, with_text,
};
use crate::restart::executable;
use crate::scratch_support::executable_on;

/// `tool_of` uses each row's `tool` member as the script-path key.
pub(super) const TOOLS: [(&str, &str); 9] = [
    (
        "chaos/tools/validate_contract.py",
        tools::chaos_validate_contract::NAME,
    ),
    (
        "chaos/judges/core/invariant.py",
        tools::chaos_judge_invariant::NAME,
    ),
    (
        "chaos/judges/core/validity.py",
        tools::chaos_judge_validity::NAME,
    ),
    (
        "chaos/judges/ordering/figure.py",
        tools::chaos_judge_figure::NAME,
    ),
    (
        "chaos/judges/ordering/validity.py",
        tools::chaos_judge_ordering_validity::NAME,
    ),
    (
        "chaos/judges/reach/reach.py",
        tools::chaos_judge_reach::NAME,
    ),
    (
        "chaos/judges/reach/validity.py",
        tools::chaos_judge_reach_validity::NAME,
    ),
    ("chaos/harness/reach.py", tools::chaos_reach_probe::NAME),
    (
        "chaos/harness/run_scenario.py",
        tools::chaos_run_scenario::NAME,
    ),
];

const FILES: [&str; 4] = [
    "contract_command_recorded.json",
    "judges_command_recorded.json",
    "harness_run_command_recorded.json",
    "harness_reach_command_recorded.json",
];

const HARNESS: &str = "chaos/harness/run_scenario.py";

/// The variables the recorder started each script with, ahead of the row's own.
pub(super) const ENVIRONMENT: [(&str, &str); 2] =
    [("LC_ALL", "C.UTF-8"), ("PATH", "/usr/bin:/bin")];

/// The stand-in `rustup` reports `HOST` as its default host and lists the toolchain `PIN-HOST`.
const HOST: &str = "replay-host";
const PIN: &str = "replay";

const RUSTUP: &str = "#!/bin/sh\ncase \"$1\" in\nshow) printf 'Default host: @HOST@\\n' ;;\n\
                      toolchain) printf '@PIN@-@HOST@\\n' ;;\n\
                      which) printf '%s\\n' '@LAUNCH@/toolchain/cargo' ;;\n*) exit 1 ;;\nesac\n";

/// The replay treats a tool still running after 120 seconds as hung.
const LIMIT: Duration = Duration::from_secs(120);

fn tool_of(row: &Object) -> &'static str {
    let script = text_of(row, "tool");
    let found = TOOLS.iter().find(|(path, _)| *path == script);
    found.unwrap_or_else(|| panic!("{script} has no tool")).1
}

fn made(directory: &Path) {
    fs::create_dir_all(directory).expect("a directory of the launcher's files is made");
}

fn placed(path: &Path, data: &[u8]) {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    file.write_all(data).expect("a launcher's file is written");
}

/// `launcher` puts the launcher, the workflow file and the link to the built binary into the tree
/// and the stand-ins into `launch` beside it, and gives the stand-in `rustup`'s directory.
pub(super) fn launcher(tree: &Tree) -> PathBuf {
    let root = &tree.root;
    for directory in ["scripts", ".github/workflows"] {
        made(&root.join(directory));
    }
    let script = fs::read(top().join("scripts/tool.sh")).expect("the checkout's launcher reads");
    placed(&root.join("scripts/tool.sh"), &script);
    let workflow = format!("env:\n  STABLE: \"{PIN}\"\n");
    placed(
        &root.join(".github/workflows/agent-checks.yml"),
        workflow.as_bytes(),
    );
    let built = root.join(format!("target/tools/{HOST}/debug"));
    made(&built);
    symlink(
        env!("CARGO_BIN_EXE_kestrike-tools"),
        built.join("kestrike-tools"),
    )
    .expect("the link to the built binary is made");
    let launch = root
        .parent()
        .expect("a tree stands in its scratch directory")
        .join("launch");
    for directory in ["bin", "toolchain"] {
        made(&launch.join(directory));
    }
    let shown = launch.to_str().expect("the scratch path is UTF-8");
    assert!(!shown.contains('\''), "the scratch path holds no quote");
    let rustup = RUSTUP
        .replace("@LAUNCH@", shown)
        .replace("@HOST@", HOST)
        .replace("@PIN@", PIN);
    executable(&launch.join("bin/rustup"), &rustup);
    for name in ["cargo", "rustc"] {
        executable(&launch.join("toolchain").join(name), "#!/bin/sh\nexit 0\n");
    }
    launch.join("bin")
}

/// `judges_named` writes the judge tools' names into the `judge` members of the tree's ledger. It
/// replaces each of the six judge script paths of `TOOLS` where the text `"judge": "` stands
/// directly ahead of it and a space behind it, and leaves every other byte. It writes the file only
/// if the text changes. It processes only readable regular files containing UTF-8 text, returns
/// where the tree holds no `chaos`, and panics where `chaos` is a link or another entry that is
/// no directory, so the write stays inside the tree.
pub(super) fn judges_named(tree: &Tree) {
    let folder = tree.root.join("chaos");
    let ledger = folder.join("ledger.json");
    let kind = |path: &Path| fs::symlink_metadata(path).map(|status| status.file_type());
    match kind(&folder) {
        Ok(kind) if kind.is_dir() => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        other => panic!("the tree's chaos is a directory: {other:?}"),
    }
    if !kind(&ledger).is_ok_and(|kind| kind.is_file()) {
        return;
    }
    let Ok(text) = fs::read_to_string(&ledger) else {
        return;
    };
    let mut named = text.clone();
    for (script, tool) in TOOLS {
        if script.starts_with("chaos/judges/") {
            named = named.replace(
                &format!("\"judge\": \"{script} "),
                &format!("\"judge\": \"{tool} "),
            );
        }
    }
    if named != text {
        fs::write(&ledger, named).expect("the ledger names the judge tools");
    }
}

/// `environment` gives the recorder's variables with the row's, a row's value taking the place of
/// the recorder's under the same name, and `stand_ins` as the first directory of `PATH`.
fn environment(tree: &Tree, row: &Object, stand_ins: &Path) -> Vec<(OsString, OsString)> {
    let own = row.get("env").and_then(object);
    let named = |name: &str| own.is_some_and(|own| own.get(name).is_some());
    let mut environ: Vec<(OsString, OsString)> = ENVIRONMENT
        .iter()
        .filter(|(name, _)| !named(name))
        .map(|(name, value)| (OsString::from(name), OsString::from(value)))
        .collect();
    for (name, value) in own.into_iter().flat_map(Object::iter) {
        let value = tree.fill(string(value).expect("a variable's value is text"));
        environ.push((
            name.to_os().expect("a variable's name"),
            OsString::from(value),
        ));
    }
    let path = environ.iter_mut().find(|(name, _)| name == "PATH");
    let (_, path) = path.expect("the recorder or the row names a search path");
    let mut first = OsString::from(stand_ins);
    first.push(":");
    first.push(&*path);
    *path = first;
    environ
}

/// `started` runs `bash scripts/tool.sh <tool> <arguments>` from the tree's top in a process group
/// of its own, with the null device as standard input and both output streams in files beside the
/// stand-ins. If the launcher runs past `LIMIT`, `started` sends `SIGKILL` to the group, waits for
/// the launcher, and panics. If a signal terminates the launcher first, `started` panics.
fn started(tree: &Tree, row: &Object, stand_ins: &Path) -> Outcome {
    assert_eq!(row.get("cwd").and_then(string), Some("<scratch>"));
    let search = std::env::var_os("PATH").expect("the test process has a search path");
    let kept = stand_ins
        .parent()
        .expect("the stand-ins stand in a directory");
    let stream = |name: &str| {
        let path = kept.join(name);
        let file = File::create(&path).expect("a stream's file is made");
        (path, file)
    };
    let ((out, stdout), (err, stderr)) = (stream("stdout"), stream("stderr"));
    let words = items_of(row, "args").iter();
    let mut command = Command::new(executable_on("bash", &search));
    command
        .arg("scripts/tool.sh")
        .arg(tool_of(row))
        .args(words.map(|word| tree.fill(string(word).expect("an argument is text"))))
        .current_dir(&tree.root)
        .env_clear()
        .envs(environment(tree, row, stand_ins))
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(stderr)
        .process_group(0);
    let mut child = command.spawn().expect("the launcher starts");
    let begun = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().expect("the launcher is waited for") {
            break status;
        }
        if begun.elapsed() > LIMIT {
            let group = i32::try_from(child.id()).expect("a process id fits");
            // SAFETY: `kill` takes two integers. The group is the one this call made for the
            // launcher, which is still unreaped, so the number names that group.
            unsafe { libc::kill(-group, libc::SIGKILL) };
            let ended = child.wait();
            panic!(
                "{}: the tool ran past {LIMIT:?}: {ended:?}",
                text_of(row, "id")
            );
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let code = status
        .code()
        .unwrap_or_else(|| panic!("the tool ended by {status}"));
    Outcome {
        stdout: fs::read(out).expect("standard output reads"),
        stderr: fs::read(err).expect("standard error reads"),
        exit: u8::try_from(code).expect("an exit status is a byte"),
    }
}

/// `usage` cuts `text` at its first usage block: the first line that starts with `usage: ` and the
/// lines behind it that start with a space.
fn usage(text: &str) -> Option<(&str, &str, &str)> {
    let mut at = 0;
    let mut lines = text.split_inclusive('\n');
    let start = loop {
        let line = lines.next()?;
        if line.starts_with("usage: ") {
            break at;
        }
        at += line.len();
    };
    let first = text[start..].split_inclusive('\n').next()?.len();
    let more: usize = text[start + first..]
        .split_inclusive('\n')
        .take_while(|line| line.starts_with(' '))
        .map(str::len)
        .sum();
    let end = start + first + more;
    Some((&text[..start], &text[start..end], &text[end..]))
}

/// `named` gives the text the tool owes on a stream for the script's `recorded` text. It writes
/// the tool name in place of `python3 -I -B {script}`, `{file}` in `usage: {file} `, and `{file}`
/// in line-leading `{file}: `. It uses the first usage block from `gave` when its
/// whitespace-separated words exactly match those of the rewritten usage block.
pub(super) fn named(row: &Object, recorded: &str, gave: &[u8]) -> String {
    let (script, tool) = (text_of(row, "tool"), tool_of(row));
    let file = script.rsplit('/').next().unwrap_or(script);
    let lead = format!("{file}: ");
    let owed = recorded
        .replace(&format!("python3 -I -B {script}"), tool)
        .replace(&format!("usage: {file} "), &format!("usage: {tool} "));
    let owed: String = owed
        .split_inclusive('\n')
        .map(|line| match line.strip_prefix(&lead) {
            Some(rest) => format!("{tool}: {rest}"),
            None => line.to_owned(),
        })
        .collect();
    let words = |block: &str| block.split_whitespace().collect::<Vec<_>>().join(" ");
    let given = std::str::from_utf8(gave).ok().and_then(usage);
    match (usage(&owed), given) {
        (Some((before, block, after)), Some((_, wrapped, _))) if words(block) == words(wrapped) => {
            format!("{before}{wrapped}{after}")
        }
        _ => owed,
    }
}

/// `adapter` gives the text each part of a row owes for a replay that started at `since`.
fn adapter(since: &str) -> impl Fn(&Object, Part<'_>, String, &[u8]) -> Result<String, String> {
    move |row, part, recorded, gave| {
        assert_eq!(rules(row, &[]), [""; 0]);
        match part {
            Part::Stdout | Part::Stderr => Ok(named(row, &recorded, gave)),
            Part::File(_) if text_of(row, "tool").starts_with("chaos/judges/") => {
                receipt(row, tool_of(row), &recorded, gave, since)
            }
            Part::File(_) => Ok(recorded),
        }
    }
}

fn differences(document: &Document, row: &Object, since: &str) -> Vec<String> {
    let tree = Tree::build(document, row);
    let stand_ins = launcher(&tree);
    if text_of(row, "tool") == HARNESS {
        judges_named(&tree);
    }
    let before = snapshot(&tree.root);
    started(&tree, row, &stand_ins).differs(&tree, &before, row, &adapter(since))
}

#[test]
fn each_switched_tool_gives_each_recorded_command_row_through_the_launcher() {
    let since = now();
    let mut faults = Vec::new();
    for name in FILES {
        let (document, rows) = document(name);
        let mut ran = 0;
        for row in document.rows() {
            let found = differences(&document, row, &since);
            ran += 1;
            if !found.is_empty() {
                let id = text_of(row, "id");
                faults.push(format!("{name}: {id}: {}", found.join("; ")));
            }
        }
        assert_eq!(ran, rows, "{name}");
    }
    assert!(
        faults.is_empty(),
        "{} rows differ\n{}",
        faults.len(),
        faults.join("\n")
    );
}

#[test]
fn a_usage_block_of_other_words_is_no_other_wrapping_of_the_recorded_block() {
    let (document, _) = document("contract_command_recorded.json");
    let row = document
        .rows()
        .find(|row| text_of(row, "id") == "form-no-arguments")
        .expect("the validator's file holds the row of an empty command line");
    let recorded = text_of(row, "stderr");
    assert!(recorded.starts_with("usage: validate_contract.py [-h] [--root ROOT]"));
    let joined = recorded
        .replace("validate_contract.py", tool_of(row))
        .replace("\n                            ", " ");
    assert_ne!(joined.lines().count(), recorded.lines().count());
    assert_eq!(named(row, recorded, joined.as_bytes()), joined);
    let other = joined.replace("[--build BUILD]", "[--built BUILD]");
    assert_ne!(other, joined);
    assert_ne!(named(row, recorded, other.as_bytes()), other);
    let fewer = joined.replace(" [--build BUILD]", "");
    assert_ne!(named(row, recorded, fewer.as_bytes()), fewer);
}

#[test]
fn each_switched_tool_has_a_passing_and_a_refusing_command_row() {
    let mut kinds = [(0, 0); TOOLS.len()];
    for name in FILES {
        let (document, _) = document(name);
        for row in document.rows() {
            let at = TOOLS
                .iter()
                .position(|(script, _)| *script == text_of(row, "tool"))
                .expect("a row names a script of TOOLS");
            let exit = match row.get("exit") {
                Some(kestrike_tools::json::Value::Integer(code)) => code.to_string(),
                other => panic!("a row's exit is an integer: {other:?}"),
            };
            if exit == "0" {
                kinds[at].0 += 1;
            } else if exit == "2" && !text_of(row, "stderr").is_empty() {
                kinds[at].1 += 1;
            }
        }
    }
    for ((_, tool), (passing, refusing)) in TOOLS.iter().zip(kinds) {
        assert!(
            passing > 0 && refusing > 0,
            "{tool}: {passing} and {refusing}"
        );
    }
}

#[test]
fn an_altered_answer_and_a_removed_refusal_make_the_command_replay_fail() {
    let since = now();
    for name in FILES {
        let (document, _) = document(name);
        let first = |want: &dyn Fn(&Object) -> bool| {
            let row = document.rows().find(|row| want(row));
            row.unwrap_or_else(|| panic!("{name} holds a row of each kind"))
        };
        let answered = first(&|row| !text_of(row, "stdout").is_empty());
        assert_eq!(differences(&document, answered, &since), [""; 0], "{name}");
        let line = format!("another answer\n{}", text_of(answered, "stdout"));
        let altered = with_text(answered, "stdout", &line);
        let found = differences(&document, &altered, &since);
        assert!(
            found.iter().any(|one| one.starts_with("stdout: ")),
            "{name}: {found:?}"
        );
        let refused =
            first(&|row| text_of(row, "stdout").is_empty() && !text_of(row, "stderr").is_empty());
        assert_eq!(differences(&document, refused, &since), [""; 0], "{name}");
        let silent = with_exit(&with_text(refused, "stderr", ""), 0);
        let found = differences(&document, &silent, &since);
        assert!(
            found.iter().any(|one| one.starts_with("stderr: ")),
            "{name}: {found:?}"
        );
        assert!(
            found.iter().any(|one| one.starts_with("exit: ")),
            "{name}: {found:?}"
        );
    }
}
