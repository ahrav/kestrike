//! For each row of four `*_command_recorded.json` files, the replay starts the built tool that took
//! the row's script's place as `bash scripts/tool.sh <tool> <the row's arguments>` from the top of
//! the row's tree, the directory the script started in, and compares standard output, standard
//! error, the exit status and the state of the tree after the start. The kind of each entry outside
//! the top-level `.git`, each file's bytes and each link's target are the only entry properties the
//! replay compares.
//!
//! The tree holds a copy of the checkout's `scripts/tool.sh`, a copy of the checkout's workflow
//! file that pins a toolchain, and a link to the tools binary Cargo built for this test executable at the path the
//! launcher starts. The copied launcher treats the tree as the checkout root. `rustup` and the
//! toolchain's `cargo` and `rustc` are stand-ins in a directory beside the tree. The stand-in
//! `rustup` stands alone in a directory that comes first on `PATH`, ahead of a `rustup` the host
//! holds. The
//! other variables are the recorder's and the row's.
//!
//! The replay compares tool output with the script's recorded output under three rules. The
//! tool's name stands where the script names its own file: after `usage: `, at the start of a line
//! ahead of `: `, and for `python3 -I -B` with the script's path in a judge's start line. The
//! argument reader indents and wraps a usage block, the `usage: ` line and the indented lines that
//! follow it, by the program name's length. For a block recorded under the script's name the tool
//! owes the block the frozen script printed under the tool's name, which [`usages`] takes from the
//! rows whose `start` names a `program`. A judge's receipt names the tool, the digest of the
//! judges' directory, the package's version and the time of the start in the four members
//! `judges::receipt` gives.
//!
//! For a row with a `start` member, the replay invokes the built binary directly as
//! `<binary> <tree> <tool> <arguments>`. `program` names the
//! file name the recorder copied the script to, the tool's name, so the argument reader printed
//! that name; the replay compares the wrapping of such a row's streams byte for byte. `terminal`
//! holds the
//! columns of a pseudoterminal on standard output. `stdout` and `stderr` say `closed` for a
//! descriptor closed at the start and `broken` for a pipe whose reading end is closed.
//! `file_size` holds the soft and hard file size limit of the start in blocks of 512 bytes, with
//! both streams in regular files.
//!
//! For a row whose `judges` member says `tools`, the replay names the judge tools in the tree, as
//! the `named` module describes.
//!
//! A row of `chaos/harness/run_scenario.py` starts on a ledger whose `judge` members name the judge
//! tools where the recorded ledger names the judge scripts: the harness tool starts a judge by its
//! tool name. The tree of a judge's row and of a harness row holds the judges' sources the build
//! hashed, at their paths below the checkout's top, where a judge the binary starts reads them.
//! `neutral_whole_recorded.json` records whole runs that require a delegated
//! cgroup from the user's service manager; the replay starts tools for rows in the four files
//! listed in `FILES`.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::symlink;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use kestrike_tools::json::{Object, Value};
use kestrike_tools::tools;

use super::judges::{now, receipt};
use super::named;
use super::roots::{Capture, broken, read};
use super::support::{
    Document, Outcome, PLACE, Part, Tree, document, items_of, object, probe_words, rules, snapshot,
    string, text_of, top, uncompared, with_exit, with_text,
};
use super::terminal::{drained, terminal};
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
    "neutral_run_command_recorded.json",
    "neutral_probe_command_recorded.json",
];

const HARNESS: &str = "chaos/harness/run_scenario.py";

/// The variables the recorder started each script with, ahead of the row's own.
pub(super) const ENVIRONMENT: [(&str, &str); 2] =
    [("LC_ALL", "C.UTF-8"), ("PATH", "/usr/bin:/bin")];

/// The stand-in `rustup` reports `HOST` as its default host and lists the toolchain of the
/// workflow's pin for that host.
const HOST: &str = "replay-host";

/// The workflow whose `STABLE` line the launcher reads, below the checkout's top.
const WORKFLOW: &str = ".github/workflows/agent-checks.yml";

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

/// `launcher` puts the checkout's launcher and workflow file and the link to the built binary into
/// the tree and the stand-ins into `launch` beside it, and gives the stand-in `rustup`'s directory.
/// The tree holds both files with the checkout's bytes, which the digest of a chaos library
/// hashes. The stand-in `rustup` lists the toolchain the workflow's one `STABLE` line pins.
/// `launcher` takes the three paths through [`Tree::below`] ahead of its first write.
pub(super) fn launcher(tree: &Tree) -> PathBuf {
    let root = &tree.root;
    let binary = format!("target/tools/{HOST}/debug/kestrike-tools");
    let [script_at, workflow_at, binary_at] =
        ["scripts/tool.sh", WORKFLOW, binary.as_str()].map(|path| tree.below(path));
    for path in [&script_at, &workflow_at, &binary_at] {
        made(
            path.parent()
                .expect("a launcher's file stands in a directory"),
        );
    }
    let script = fs::read(top().join("scripts/tool.sh")).expect("the checkout's launcher reads");
    placed(&script_at, &script);
    let workflow = fs::read_to_string(top().join(WORKFLOW)).expect("the workflow reads");
    let mut pins = workflow.lines().filter_map(|line| {
        let (pin, _) = line
            .trim_start()
            .strip_prefix("STABLE: \"")?
            .split_once('"')?;
        Some(pin)
    });
    let pin = pins.next().expect("the workflow pins a toolchain");
    assert_eq!(pins.next(), None, "the workflow pins one toolchain");
    let named = |byte: u8| byte.is_ascii_alphanumeric() || b".-_".contains(&byte);
    assert!(
        !pin.is_empty() && pin.bytes().all(named),
        "{pin:?} is no toolchain's name"
    );
    placed(&workflow_at, workflow.as_bytes());
    symlink(env!("CARGO_BIN_EXE_kestrike-tools"), &binary_at)
        .expect("the link to the built binary is made");
    let launch = root
        .parent()
        .expect("a tree stands in its scratch directory")
        .join("launch");
    for directory in ["bin", "toolchain"] {
        made(&launch.join(directory));
    }
    let shown = launch.to_str().expect("the scratch path is UTF-8");
    assert!(
        !shown.contains(['\'', ':']),
        "the scratch path holds no quote and no colon, which ends an entry of PATH"
    );
    let rustup = RUSTUP
        .replace("@LAUNCH@", shown)
        .replace("@HOST@", HOST)
        .replace("@PIN@", pin);
    executable(&launch.join("bin/rustup"), &rustup);
    for name in ["cargo", "rustc"] {
        executable(&launch.join("toolchain").join(name), "#!/bin/sh\nexit 0\n");
    }
    launch.join("bin")
}

fn displacing(kept: &str) -> String {
    format!(
        "#!/bin/sh\nprintf 'out held\\n'\nprintf 'err held\\n' >&2\n\
         for name in stdout stderr; do\n\
         rm {kept}/$name && printf 'planted\\n' >{kept}/$name || exit 1\ndone\nexit 7\n"
    )
}

/// A start through `bash scripts/tool.sh` in `tree` runs the stand-in of [`displacing`].
pub(super) fn displaced(tree: &Tree, kept: &str) {
    let script_at = tree.below("scripts/tool.sh");
    made(
        script_at
            .parent()
            .expect("the launcher stands in a directory"),
    );
    placed(&script_at, displacing(kept).as_bytes());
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
/// the recorder's under the same name. When `stand_ins` is `Some(dir)`, `environment` makes `dir`
/// the first directory of `PATH`.
fn environment(tree: &Tree, row: &Object, stand_ins: Option<&Path>) -> Vec<(OsString, OsString)> {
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
    let Some(stand_ins) = stand_ins else {
        return environ;
    };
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
    let ((stdout, out), (stderr, err)) =
        (Capture::made(kept, "stdout"), Capture::made(kept, "stderr"));
    let words = items_of(row, "args").iter();
    let mut command = Command::new(executable_on("bash", &search));
    command
        .arg("scripts/tool.sh")
        .arg(tool_of(row))
        .args(words.map(|word| tree.fill(string(word).expect("an argument is text"))))
        .current_dir(&tree.root)
        .env_clear()
        .envs(environment(tree, row, Some(stand_ins)))
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(stderr)
        .process_group(0);
    let child = command.spawn().expect("the launcher starts");
    let status = waited(child, row);
    let code = status
        .code()
        .unwrap_or_else(|| panic!("the tool ended by {status}"));
    Outcome {
        stdout: read(Some(&out)),
        stderr: read(Some(&err)),
        exit: u8::try_from(code).expect("an exit status is a byte"),
    }
}

/// `waited` waits for `child`, which leads a process group of its own. If the child runs past
/// `LIMIT`, `waited` sends `SIGKILL` to the group, waits for the child, and panics.
fn waited(mut child: Child, row: &Object) -> ExitStatus {
    let begun = Instant::now();
    loop {
        if let Some(status) = child.try_wait().expect("the start is waited for") {
            return status;
        }
        if begun.elapsed() > LIMIT {
            let group = i32::try_from(child.id()).expect("a process id fits");
            // SAFETY: `kill` takes two integers. The group is the one the caller made for the
            // child, which is still unreaped, so the number names that group.
            unsafe { libc::kill(-group, libc::SIGKILL) };
            let ended = child.wait();
            panic!(
                "{}: the tool ran past {LIMIT:?}: {ended:?}",
                text_of(row, "id")
            );
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// `shaped` runs the built binary for `row` from the tree's top in a process group of its own,
/// with the null device as standard input. A shell sets the file size limit when `start` specifies
/// `file_size` and closes each output stream marked `closed` before executing the binary. A stream
/// marked `broken` is the writing end of a pipe whose reading end is closed, and a `terminal` is a
/// pseudoterminal on standard output. Each other stream is a file beside the tree.
///
/// # Errors
///
/// `shaped` returns `Err` with a message containing the exit status when a signal terminates the
/// tool.
fn shaped(tree: &Tree, row: &Object, start: &Object) -> Result<Outcome, String> {
    let binary = Path::new(env!("CARGO_BIN_EXE_kestrike-tools"));
    shaped_by(tree, row, start, binary)
}

/// `shaped_by` is [`shaped`] with `binary` as the program the shell executes.
fn shaped_by(tree: &Tree, row: &Object, start: &Object, binary: &Path) -> Result<Outcome, String> {
    assert_eq!(row.get("cwd").and_then(string), Some("<scratch>"));
    let search = std::env::var_os("PATH").expect("the test process has a search path");
    let kept = tree
        .root
        .parent()
        .expect("a tree stands in its scratch directory");
    let end = |name: &str| match start.get(name).map(string) {
        None => "",
        Some(Some(end @ ("closed" | "broken"))) => end,
        other => panic!("a stream is closed or broken: {other:?}"),
    };
    let mut script = match start.get("file_size") {
        None => String::new(),
        Some(Value::Integer(blocks)) => format!("ulimit -f {blocks} && "),
        other => panic!("a file size limit is a count of blocks: {other:?}"),
    };
    script.push_str("exec \"$@\"");
    for (number, name) in [(1, "stdout"), (2, "stderr")] {
        if end(name) == "closed" {
            script.push_str(&format!(" {number}>&-"));
        }
    }
    let mut command = Command::new(executable_on("sh", &search));
    let words = items_of(row, "args").iter();
    command
        .args(["-c", &script, "sh"])
        .arg(binary)
        .arg(&tree.root)
        .arg(tool_of(row))
        .args(words.map(|word| tree.fill(string(word).expect("an argument is text"))))
        .current_dir(&tree.root)
        .env_clear()
        .envs(environment(tree, row, None))
        .stdin(Stdio::null())
        .process_group(0);
    let columns = match start.get("terminal") {
        None => None,
        Some(Value::Integer(columns)) => Some(columns.to_string().parse::<u16>()),
        other => panic!("a terminal's columns are a number: {other:?}"),
    };
    let mut master = None;
    let mut captures = [None, None];
    for (at, name) in ["stdout", "stderr"].into_iter().enumerate() {
        let stream = if end(name) == "broken" {
            Stdio::from(broken())
        } else if let (0, Some(columns)) = (at, &columns) {
            let columns = columns.clone().expect("a terminal's columns fit");
            let (end, other) = terminal(columns);
            master = Some(end);
            Stdio::from(other)
        } else {
            let (file, capture) = Capture::made(kept, name);
            captures[at] = Some(capture);
            Stdio::from(file)
        };
        if at == 0 {
            command.stdout(stream);
        } else {
            command.stderr(stream);
        }
    }
    let mut child = command.spawn().expect("the tool starts");
    drop(command);
    let shown = master.map(|mut master| drained(&mut master, &mut child));
    let status = waited(child, row);
    let code = status.code().and_then(|code| u8::try_from(code).ok());
    let exit = code.ok_or_else(|| format!("the tool ended by {status}"))?;
    Ok(Outcome {
        stdout: shown.unwrap_or_else(|| read(captures[0].as_ref())),
        stderr: read(captures[1].as_ref()),
        exit,
    })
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

fn shape(row: &Object) -> Option<&Object> {
    row.get("start").and_then(object)
}

/// `usages` gives, under each script's path, the usage block the frozen script printed under its
/// tool's name at the argument reader's own width: the first block found by searching `stderr`
/// then `stdout` in rows whose `start` names a `program` and no `terminal` and whose variables
/// name no `COLUMNS`.
fn usages() -> &'static BTreeMap<String, String> {
    static USAGES: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    USAGES.get_or_init(|| {
        let mut found = BTreeMap::new();
        for name in FILES {
            let (document, _) = document(name);
            for row in document.rows() {
                let own = row.get("env").and_then(object);
                let plain = shape(row).is_some_and(|start| {
                    start.get("program").is_some() && start.get("terminal").is_none()
                });
                if !plain || own.is_some_and(|own| own.get("COLUMNS").is_some()) {
                    continue;
                }
                let block = ["stderr", "stdout"]
                    .into_iter()
                    .find_map(|stream| usage(text_of(row, stream)));
                if let Some((_, block, _)) = block {
                    found
                        .entry(text_of(row, "tool").to_owned())
                        .or_insert_with(|| block.to_owned());
                }
            }
        }
        found
    })
}

/// `named` gives the text the tool owes on a stream for the script's `recorded` text. It writes
/// the tool name in place of `python3 -I -B {script}`, `{file}` in `usage: {file} `, and `{file}`
/// in line-leading `{file}: `. In place of the first usage block it writes the block of
/// [`usages`] for the script when both blocks hold the same whitespace-separated words. For the
/// reach probe (`tools::chaos_reach_probe::NAME`), `named` applies [`probe_words`] before comparing
/// usage blocks.
pub(super) fn named(row: &Object, recorded: &str) -> String {
    let (script, tool) = (text_of(row, "tool"), tool_of(row));
    let file = script.rsplit('/').next().unwrap_or(script);
    let lead = format!("{file}: ");
    let owed = recorded
        .replace(&format!("python3 -I -B {script}"), tool)
        .replace(&format!("usage: {file} "), &format!("usage: {tool} "));
    let owed = match tool == tools::chaos_reach_probe::NAME {
        true => String::from_utf8(probe_words(owed.as_bytes())).expect("the text stays UTF-8"),
        false => owed,
    };
    let owed: String = owed
        .split_inclusive('\n')
        .map(|line| match line.strip_prefix(&lead) {
            Some(rest) => format!("{tool}: {rest}"),
            None => line.to_owned(),
        })
        .collect();
    let words = |block: &str| block.split_whitespace().collect::<Vec<_>>().join(" ");
    match (usage(&owed), usages().get(script)) {
        (Some((before, block, after)), Some(wrapped)) if words(block) == words(wrapped) => {
            format!("{before}{wrapped}{after}")
        }
        _ => owed,
    }
}

/// `copied` gives the text a stream owes for a row the recorder started from a copy of the script
/// named `program`: the recorded text, with `program` in place of `python3 -I -B` and the copy's
/// path and in place of the script's file name behind `usage: `.
fn copied(row: &Object, program: &str, recorded: &str) -> String {
    let script = text_of(row, "tool");
    let (folder, file) = script
        .rsplit_once('/')
        .expect("a script stands in a directory");
    recorded
        .replace(&format!("python3 -I -B {folder}/{program}"), program)
        .replace(&format!("usage: {file} "), &format!("usage: {program} "))
}

/// `limited` gives the text a stream owes under the row's file size limit: the longest UTF-8
/// prefix of the whole output that fits within the byte limit after [`named`] rewrites it. A
/// recorded stream below the limit is the whole output. For a stream of the limit's length, the
/// whole output is the stream of the row this row was recorded from, whose id is this row's id up
/// to its last `.`. `limited` gives `None` when that stream does not start with the recorded
/// one, and when the whole output names the tree or a commit.
fn limited(document: &Document, row: &Object, key: &str) -> Option<String> {
    let blocks = match shape(row)?.get("file_size")? {
        Value::Integer(blocks) => blocks.to_string().parse::<usize>().ok()?,
        other => panic!("a file size limit is a count of blocks: {other:?}"),
    };
    let limit = blocks.checked_mul(512)?;
    let cut = text_of(row, key);
    let whole = if cut.len() < limit {
        cut
    } else {
        let (plain, _) = text_of(row, "id").rsplit_once('.')?;
        let whole = document
            .rows()
            .find(|other| text_of(other, "id") == plain)?;
        text_of(whole, key)
    };
    if !whole.starts_with(cut) || whole.contains(PLACE) || whole.contains("<commit>") {
        return None;
    }
    let mut owed = named(row, whole);
    let mut end = limit.min(owed.len());
    while !owed.is_char_boundary(end) {
        end -= 1;
    }
    owed.truncate(end);
    Some(owed)
}

/// `adapter` gives the text each part of a row owes for a replay that started at `since`. A stream
/// of a row whose `start` names a `program`, the tool's name, owes the text [`copied`] gives. For
/// other streams, the adapter uses the text from [`limited`] only when `named::named(row)` is
/// false and [`limited`] returns `Some`.
fn adapter<'a>(
    document: &'a Document,
    since: &'a str,
) -> impl Fn(&Object, Part<'_>, String, &[u8]) -> Result<String, String> + 'a {
    move |row, part, recorded, gave| {
        let ruled = !rules(row, &["claim-not-compared"]).is_empty();
        let program = shape(row).and_then(|start| start.get("program").and_then(string));
        assert!(program.is_none_or(|program| program == tool_of(row)));
        assert!(!ruled || (program.is_none() && !named::named(row)));
        let cut = match part {
            Part::Stdout => limited(document, row, "stdout"),
            Part::Stderr => limited(document, row, "stderr"),
            Part::File(_) => None,
        };
        match (part, program) {
            (Part::Stdout | Part::Stderr, Some(program)) => Ok(copied(row, program, &recorded)),
            (Part::Stdout | Part::Stderr, None) if named::named(row) => {
                Ok(named::built(&self::named(row, &recorded)))
            }
            (Part::Stdout | Part::Stderr, None) => {
                Ok(cut.unwrap_or_else(|| uncompared(row, part, self::named(row, &recorded))))
            }
            (Part::File(_), _) if text_of(row, "tool").starts_with("chaos/judges/") => {
                receipt(row, tool_of(row), &recorded, gave, since)
            }
            (Part::File(_), _) => Ok(recorded),
        }
    }
}

fn differences(document: &Document, row: &Object, since: &str) -> Vec<String> {
    let tree = Tree::build(document, row);
    let stand_ins = shape(row).is_none().then(|| launcher(&tree));
    let script = text_of(row, "tool");
    if script == HARNESS {
        judges_named(&tree);
    }
    if script == HARNESS || script.starts_with("chaos/judges/") {
        tree.sources("chaos_judges");
    }
    if named::named(row) {
        named::tools_named(&tree);
    }
    let before = snapshot(&tree.root);
    let ran = match (shape(row), &stand_ins) {
        (Some(start), _) => shaped(&tree, row, start),
        (None, Some(stand_ins)) => Ok(started(&tree, row, stand_ins)),
        (None, None) => unreachable!("a plain start has its stand-ins"),
    };
    match ran {
        Ok(outcome) => outcome.differs(&tree, &before, row, &adapter(document, since)),
        Err(why) => vec![format!("start: {why}")],
    }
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
fn a_limited_stream_is_owed_within_its_limit_under_the_tool_s_name() {
    let mut limited_rows = 0;
    for name in FILES {
        let (document, _) = document(name);
        for row in document.rows() {
            let blocks = match shape(row).and_then(|start| start.get("file_size")) {
                Some(Value::Integer(blocks)) => blocks.to_string().parse::<usize>(),
                _ => continue,
            };
            let limit = 512 * blocks.expect("a count of blocks");
            for key in ["stdout", "stderr"] {
                let owed =
                    limited(&document, row, key).unwrap_or_else(|| named(row, text_of(row, key)));
                let id = text_of(row, "id");
                assert!(owed.len() <= limit, "{name}: {id}: {key}");
            }
            limited_rows += 1;
        }
    }
    assert_eq!(limited_rows, 130);
    let (validator, _) = document("contract_command_recorded.json");
    let row = |id: &str| {
        let row = validator.rows().find(|row| text_of(row, "id") == id);
        row.unwrap_or_else(|| panic!("the validator's file holds {id}"))
    };
    let help = text_of(row("usage.chaos-validate-contract.help.plain"), "stdout");
    let cut = limited(&validator, row("form-help.file-size-1"), "stdout");
    assert_eq!(cut.as_deref(), Some(&help[..512]));
}

#[test]
fn a_usage_block_is_owed_in_the_wrapping_recorded_under_the_tool_s_name() {
    let (validator, _) = document("contract_command_recorded.json");
    let row = validator
        .rows()
        .find(|row| text_of(row, "id") == "form-no-arguments")
        .expect("the validator's file holds the row of an empty command line");
    let recorded = text_of(row, "stderr");
    assert!(recorded.starts_with("usage: validate_contract.py [-h] [--root ROOT]"));
    let pinned = &usages()[text_of(row, "tool")];
    assert!(pinned.starts_with("usage: chaos-validate-contract [-h] [--root ROOT]"));
    let owed = named(row, recorded);
    assert!(owed.starts_with(pinned.as_str()), "{owed}");
    let joined = recorded
        .replace("validate_contract.py", tool_of(row))
        .replace("\n                            ", " ");
    assert_ne!(joined.lines().count(), recorded.lines().count());
    assert_ne!(owed, joined);
    let mut blocks = 0;
    for name in FILES {
        let (document, _) = document(name);
        for row in document.rows() {
            let exact = shape(row).is_some_and(|start| start.get("program").is_some());
            for stream in ["stdout", "stderr"] {
                let recorded = text_of(row, stream);
                if exact || usage(recorded).is_none() {
                    continue;
                }
                let pinned = usages().get(text_of(row, "tool"));
                let pinned = pinned.unwrap_or_else(|| panic!("{name} holds a usage block"));
                let id = text_of(row, "id");
                assert!(named(row, recorded).contains(pinned.as_str()), "{id}");
                blocks += 1;
            }
        }
    }
    assert!(blocks > 0);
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

#[test]
fn a_start_gives_what_its_streams_took_where_another_file_takes_their_names() {
    let (document, _) = document(FILES[0]);
    let row = document
        .rows()
        .find(|row| shape(row).is_none() && row.get("env").is_none())
        .expect("the file holds a plain row under the recorder's variables");
    let owed = (b"out held\n".to_vec(), b"err held\n".to_vec(), 7);
    let gave = |outcome: Outcome| (outcome.stdout, outcome.stderr, outcome.exit);
    let beside = |tree: &Tree, name: &str| {
        let scratch = tree.root.parent();
        scratch.expect("a tree stands in its scratch").join(name)
    };

    let tree = Tree::build(&document, row);
    let stand_ins = beside(&tree, "launch").join("bin");
    made(&stand_ins);
    displaced(&tree, "../launch");
    let ran = started(&tree, row, &stand_ins);
    assert_eq!(gave(ran), owed, "the launcher's start");

    let tree = Tree::build(&document, row);
    let stand_in = beside(&tree, "displacing");
    executable(&stand_in, &displacing(".."));
    let ran = shaped_by(&tree, row, &Object::new(), &stand_in);
    assert_eq!(ran.map(gave), Ok(owed), "the shaped start");
}
