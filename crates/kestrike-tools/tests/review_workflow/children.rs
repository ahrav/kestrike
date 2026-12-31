//! The `bash` runs of the review workflow cases. Each call of [`fetch`], [`first_step`], [`classed`]
//! and [`tree`] builds a new [`Tree`] and writes each stand-in of its `bin/` with [`executable`];
//! before a child starts, each of those it needs must be the first program of its name on the
//! child's `PATH` that this process may execute. [`first_step`] and [`classed`] write the body and
//! [`tree`] the stand-in of `scripts/tool.sh` as a plain file, which `bash` reads by its path.
//! [`bounded`] starts the child with the null device as standard input, pipes for both output
//! streams and a process group of its own.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use kestrike_tools::json::{self, Value};
use kestrike_tools::text::newlines;

use crate::pre_push_checks::push::Run;
use crate::restart::{bounded, executable};
use crate::scratch_support::{executable_on, scratch_root};

use super::workflow::{BASE_REF, HEAD_SHA, NUMBER, REPO, read};
use super::{Tree, directory, write};

/// The longest run of a child, on the monotonic clock.
pub const LIMIT: Duration = Duration::from_secs(120);

/// The commit id that the `gh` stand-in prints as the tip of the base branch. It differs from
/// `MERGE_BASE` and `HEAD_SHA`, and the stand-in answers the compare of this id alone, so a compare
/// that got its answer took its base from the stand-in's first answer.
pub const BASE_TIP: &str = "3f8a6c1d9e2b47050a1c8e6f4b2d9073c5e1a8f6";

/// The commit id that the `gh` stand-in prints as the merge base. It differs from `BASE_TIP` and
/// `HEAD_SHA`, so a `git` call that names it took it from the stand-in's output.
pub const MERGE_BASE: &str = "7c9e1f4a2b6d8035e7a1c4f9b2d6083a5e7c1f49";

/// The commit id of the run's copy of the workflow. It differs from `HEAD_SHA`, so a fetch that names it
/// took it from `GITHUB_WORKFLOW_SHA`.
pub const WORKFLOW_SHA: &str = "b1d4e7f20a3c5968d7e0f1a2b3c4d5e6f7081929";

/// The `gh` stand-in first appends one line to `$GH_CALLS`: the count of its arguments, a space and the
/// arguments joined with spaces. It answers a call `pr comment <number> --repo <name> --body-file <file>`
/// by a copy of the file's bytes in `$GH_CALLS.body`, and exits 1 where the copy fails. It answers a call
/// of four arguments, `api <endpoint> --jq <filter>`, by its endpoint and its filter, each whole:
/// `BASE_TIP` for the reference of the branch `BASE_REF` by its full name with the filter `.object.sha`,
/// and `MERGE_BASE` for the compare of `BASE_TIP` and `HEAD_SHA` with the filter
/// `.merge_base_commit.sha`. For any other arguments it names them on standard error and exits 1, and it
/// exits 1 where the write of its answer fails. Where `$GH_FAILS` is set and not empty, it counts the
/// lines of `$GH_CALLS` behind an answer to `api` and exits 1 where that count fails; where `$GH_FAILS`
/// is the count, the call has printed its answer and exits 1, so a body that passes over that status goes
/// on with a usable id.
fn gh() -> String {
    format!(
        "#!/bin/sh\n\
         printf '%s %s\\n' \"$#\" \"$*\" >> \"$GH_CALLS\" || exit 1\n\
         if [ \"$#\" -eq 7 ] && [ \"$1 $2 $4 $6\" = 'pr comment --repo --body-file' ]; then\n\
         cat -- \"$7\" > \"$GH_CALLS.body\" || exit 1; exit 0\n\
         fi\n\
         refused() {{ echo \"gh: the stand-in answers no call of: $*\" >&2; exit 1; }}\n\
         [ \"$#\" -eq 4 ] && [ \"$1\" = api ] && [ \"$3\" = --jq ] || refused \"$@\"\n\
         case \"$2\" in\n\
         'repos/{REPO}/git/ref/heads/{BASE_REF}')\n\
         [ \"$4\" = .object.sha ] || refused \"$@\"; printf '%s\\n' {BASE_TIP} || exit 1 ;;\n\
         'repos/{REPO}/compare/{BASE_TIP}...{HEAD_SHA}')\n\
         [ \"$4\" = .merge_base_commit.sha ] || refused \"$@\"; printf '%s\\n' {MERGE_BASE} || exit 1 ;;\n\
         *) refused \"$@\" ;;\n\
         esac\n\
         [ -n \"${{GH_FAILS-}}\" ] || exit 0\n\
         asked=$(wc -l < \"$GH_CALLS\") || exit 1\n\
         [ \"$GH_FAILS\" != \"$(( asked ))\" ] || exit 1\n"
    )
}

/// The `git` stand-in first appends one byte to `$GIT_CALLS.started` with the shell's builtin `printf`,
/// so the byte records the start even if record creation fails. The stand-in then appends one
/// record to `$GIT_CALLS`: a line `call`, a line `args <hex>` with its NUL-terminated arguments, a line
/// `config <hex>` with the NUL-terminated entries of `/proc/$$/environ` whose names start with
/// `GIT_CONFIG_`, and a line `end`. The stand-in builds the record in PID-specific files, writes them
/// with `>|` to permit replacement under `noclobber`, and appends the record with one `cat` under
/// `flock` on `$GIT_CALLS.lock`. It exits 1 before it appends the record if `grep` returns a status
/// other than 0 or 1 or `od` or `tr` fails, and exits 1 after appending the record if it receives no
/// arguments. It prints `$GIT_INFO` for `rev-parse` and exits 1 where that write fails. Where
/// `$GIT_FAILS` is set and is its first argument, it exits 1 behind its record. Where `$LAUNCHER` is set
/// and not empty, `fetch` leaves the file `fetched` in the working directory, and `checkout` writes
/// `$LAUNCHER` to `scripts/tool.sh` there and exits 1 in a directory that no `fetch` ran in.
const GIT: &str = "#!/bin/sh\n\
printf x >> \"$GIT_CALLS.started\" || exit 1\n\
own=\"$GIT_CALLS.$$\"\n\
hex() { od -An -v -tx1 < \"$1\" >| \"$own.hex\" || return 1; tr -d ' \\n' < \"$own.hex\"; }\n\
LC_ALL=C grep -az '^GIT_CONFIG_' \"/proc/$$/environ\" >| \"$own.config\" || [ \"$?\" -eq 1 ] || exit 1\n\
: >| \"$own.args\" || exit 1\n\
[ \"$#\" -eq 0 ] || printf '%s\\0' \"$@\" >| \"$own.args\" || exit 1\n\
args=$(hex \"$own.args\") || exit 1\n\
config=$(hex \"$own.config\") || exit 1\n\
printf 'call\\nargs %s\\nconfig %s\\nend\\n' \"$args\" \"$config\" >| \"$own.record\" || exit 1\n\
flock \"$GIT_CALLS.lock\" cat \"$own.record\" >> \"$GIT_CALLS\" || exit 1\n\
rm -f -- \"$own.config\" \"$own.args\" \"$own.hex\" \"$own.record\" || exit 1\n\
[ \"$#\" -gt 0 ] || exit 1\n\
if [ \"$1\" = rev-parse ]; then printf '%s\\n' \"$GIT_INFO\" || exit 1; fi\n\
[ \"${GIT_FAILS+set}\" != set ] || [ \"$GIT_FAILS\" != \"$1\" ] || exit 1\n\
[ -n \"${LAUNCHER-}\" ] || exit 0\n\
case \"$1\" in\n\
fetch) : > fetched ;;\n\
checkout) [ -f fetched ] && mkdir scripts && printf '%s' \"$LAUNCHER\" > scripts/tool.sh ;;\n\
esac\n";

/// The `timeout` stand-in takes one option, a limit and a command. It prints the first four words of its
/// arguments behind `limit`, and runs the command or, where `$REACHED` is the command's name, exits 124
/// without it, as `timeout` does at its limit.
const TIMEOUT: &str = "#!/bin/sh\n\
printf 'limit %s\\n' \"$1 $2 $3 $4\" || exit 1\n\
shift 2\n\
[ \"${REACHED-}\" != \"$1\" ] || exit 124\n\
exec \"$@\"\n";

/// The stand-in of `scripts/tool.sh` in the tree that the post step fetches. It prints its working
/// directory, `CARGO_HOME` and its arguments, each path below `RUNNER_TEMP` without that directory, then
/// the configuration under `CARGO_HOME` and the name of each exported variable, and becomes the built
/// binary, which so starts in the environment that the names describe.
pub const LAUNCHER: &str = "\
printf '%s\\n' \"in ${PWD#\"$RUNNER_TEMP/\"}\" \"under ${CARGO_HOME#\"$RUNNER_TEMP/\"}\" \"${*#\"$RUNNER_TEMP/\"}\"\n\
cat \"$CARGO_HOME/config.toml\"\n\
compgen -e | sort | tr '\\n' ' '\n\
echo\n\
exec \"$BINARY\" \"$PWD\" \"$@\"\n";

/// The `python3` stand-in takes the validator's path from its own: a child that finds it on `PATH`
/// starts it as `<root>/bin/python3`, and the validator is `<root>/chaos/tools/validate_contract.py`.
/// It passes over the options `-I`, `-B`, `-E`, `-s`, `-S` and `-u`, and the options `-X` and `-W` with
/// their values; `--` ends option parsing. If it encounters an unrecognized option before the script
/// operand, it exits 2 with nothing on standard output. Where its script operand names no readable
/// regular file, it exits 1 for a directory and 2 otherwise, with nothing on standard output. With no
/// operand it exits 0 silently. For a readable regular file other than the validator it exits 1. For the
/// validator it prints `rendered` and exits with `${FAIL-0}`, 0 where `FAIL` is unset.
const PYTHON: &str = "#!/bin/sh\n\
validator=\"${0%/bin/python3}/chaos/tools/validate_contract.py\"\n\
while [ \"$#\" -gt 0 ]; do\n\
  case $1 in\n\
    --) shift; break ;;\n\
    -[IBEsSu]) shift ;;\n\
    -[XW]) [ \"$#\" -gt 1 ] || exit 2; shift 2 ;;\n\
    -[XW]?*) shift ;;\n\
    -*) echo \"python3: the stand-in runs no script for $1\" >&2; exit 2 ;;\n\
    *) break ;;\n\
  esac\n\
done\n\
[ \"$#\" -gt 0 ] || exit 0\n\
if [ -d \"$1\" ]; then echo \"python3: can't find '__main__' module in '$1'\" >&2; exit 1; fi\n\
if [ ! -f \"$1\" ] || [ ! -r \"$1\" ]; then echo \"python3: can't open file '$1'\" >&2; exit 2; fi\n\
if [ ! \"$1\" -ef \"$validator\" ]; then echo \"python3: '$1' runs no validator\" >&2; exit 1; fi\n\
echo rendered\n\
exit \"${FAIL-0}\"\n";

/// The `scripts/tool.sh` stand-in, which `bash` runs: for the tool `chaos-validate-contract` it prints
/// `rendered` and exits with `${FAIL-0}`; for any other tool it exits 2.
const TOOL: &str = "[ \"${1-}\" = chaos-validate-contract ] || exit 2\n\
echo rendered\n\
exit \"${FAIL-0}\"\n";

/// `config` holds the `GIT_CONFIG_` entries from the stand-in's starting environment.
#[derive(Debug, PartialEq, Eq)]
pub struct Call {
    pub argv: Vec<Vec<u8>>,
    pub config: BTreeMap<Vec<u8>, Vec<u8>>,
}

/// `decoded` reads both streams as UTF-8, with `\r\n` and `\r` read as `\n`.
///
/// # Panics
///
/// `decoded` panics where a stream holds bytes outside UTF-8.
pub fn decoded(output: std::process::Output) -> Run {
    let text = |bytes: Vec<u8>, name: &str| {
        let text = String::from_utf8(bytes);
        newlines(text.unwrap_or_else(|error| panic!("the child's {name} is no UTF-8: {error}")))
    };
    Run {
        code: output.status.code(),
        stdout: text(output.stdout, "standard output"),
        stderr: text(output.stderr, "standard error"),
    }
}

/// # Panics
///
/// `unhex` panics where `hex` has an odd length or holds a character other than a lowercase hexadecimal
/// digit.
fn unhex(hex: &str) -> Vec<u8> {
    assert!(
        hex.len().is_multiple_of(2),
        "{hex:?} holds an odd count of digits"
    );
    let digit = |byte: u8| match byte {
        b'0'..=b'9' => byte - b'0',
        b'a'..=b'f' => byte - b'a' + 10,
        _ => panic!("{hex:?} holds {:?}", char::from(byte)),
    };
    hex.as_bytes()
        .chunks(2)
        .map(|pair| digit(pair[0]) << 4 | digit(pair[1]))
        .collect()
}

/// `terminated` splits a field of NUL-terminated values; an empty field holds no value, and the field
/// `\0` holds one empty value.
///
/// # Panics
///
/// `terminated` panics where a nonempty `field` ends without a NUL.
fn terminated(field: &[u8]) -> Vec<Vec<u8>> {
    if field.is_empty() {
        return Vec::new();
    }
    let values = field.strip_suffix(b"\0");
    let values = values.unwrap_or_else(|| panic!("{field:?} ends without its NUL"));
    values
        .split(|&byte| byte == 0)
        .map(<[u8]>::to_vec)
        .collect()
}

/// `calls` parses the `git` stand-in's record: each call is the lines `call`, `args`, `config` and
/// `end`, each ending with `\n`. An empty record yields no calls.
///
/// # Panics
///
/// `calls` panics if a line is missing or out of order, a field fails to decode from pairs of lowercase
/// hexadecimal digits, a value lacks its NUL, an entry of `config` lacks its `=`, or a name stands twice
/// in one call.
pub fn calls(record: &[u8]) -> Vec<Call> {
    let record = std::str::from_utf8(record).expect("the record is ASCII");
    let body = record.strip_suffix('\n').unwrap_or_else(|| {
        assert!(
            record.is_empty(),
            "the record ends inside a line: {record:?}"
        );
        ""
    });
    let mut calls = Vec::new();
    let mut lines = body.split('\n').filter(|_| !record.is_empty());
    while let Some(line) = lines.next() {
        assert_eq!(line, "call", "a record starts with `call`");
        let mut field = |name: &str| {
            let line = lines.next();
            let line = line.unwrap_or_else(|| panic!("the record ends before `{name}`"));
            let value = line
                .strip_prefix(name)
                .and_then(|rest| rest.strip_prefix(' '));
            unhex(value.unwrap_or_else(|| panic!("{line:?} stands where `{name}` belongs")))
        };
        let argv = terminated(&field("args"));
        let entries = terminated(&field("config"));
        assert_eq!(lines.next(), Some("end"), "a record ends with `end`");
        let mut config = BTreeMap::new();
        for entry in entries {
            let at = entry.iter().position(|&byte| byte == b'=');
            let at = at.unwrap_or_else(|| panic!("the entry {entry:?} holds no `=`"));
            let name = entry[..at].to_vec();
            let earlier = config.insert(name, entry[at + 1..].to_vec());
            assert!(
                earlier.is_none(),
                "{entry:?} names a variable twice in one call"
            );
        }
        calls.push(Call { argv, config });
    }
    calls
}

pub struct Transcript {
    pub record: Result<Vec<u8>, String>,
    pub started: usize,
    /// The lines the `gh` stand-in appended to its record, one for each of its starts, in their order.
    pub requests: Vec<String>,
    /// The bytes that the `gh` stand-in read from the file behind `--body-file`.
    pub posted: Option<Vec<u8>>,
    /// The scratch tree that the run made, started its child in and read both records from. The run
    /// removes it at its end.
    pub tree: PathBuf,
}

impl Transcript {
    /// # Panics
    ///
    /// `complete` panics where the record could not be read, where [`calls`] panics, or where the count
    /// of records differs from the count of starts.
    pub fn complete(&self) -> Vec<Call> {
        let record = self.record.as_ref();
        let calls = calls(record.unwrap_or_else(|error| panic!("{error}")));
        assert_eq!(
            calls.len(),
            self.started,
            "one record for each start: {calls:?}"
        );
        calls
    }
}

/// # Panics
///
/// `binaries` holds a `:`, which would cut it into two entries of `PATH`.
pub fn on_path(binaries: &Path) -> OsString {
    let path = std::env::var_os("PATH").expect("the test process has a PATH");
    ahead_of(binaries, &path)
}

/// `ahead_of` returns the `PATH` that holds `binaries` and then each entry of `caller`, a `PATH`.
///
/// # Panics
///
/// `binaries` holds a `:`, which would cut it into two entries of `PATH`.
pub fn ahead_of(binaries: &Path, caller: &OsStr) -> OsString {
    let entries = std::iter::once(binaries.to_path_buf()).chain(std::env::split_paths(caller));
    std::env::join_paths(entries)
        .unwrap_or_else(|error| panic!("{} stands on no PATH: {error}", binaries.display()))
}

/// # Panics
///
/// `first` panics where the first program named `name` on `path` that this process may execute is
/// another file than the stand-in under `binaries`, as on a scratch mount that refuses execution.
pub fn first(binaries: &Path, path: &OsStr, name: &str) {
    let found = executable_on(name, path);
    assert_eq!(found, binaries.join(name), "{name} on the child's PATH");
}

/// `fetch` runs `body` as `bash --noprofile --norc -eo pipefail -c <body>` in a scratch tree with the
/// `gh` and `git` stand-ins first on `PATH`. The child gets `PATH`, the variables of the workflow's
/// step set to one pull request, `GH_TOKEN` as `token`, the stand-ins' `GH_CALLS`, `GIT_CALLS` and
/// `GIT_INFO`, and no other variable of the test process: under these options noninteractive `bash`
/// still runs the file a caller's `BASH_ENV` names, and a caller's `GIT_CONFIG_*` would stand in the
/// record. A
/// record of `git` that was never created reads as the error of its read, a missing file of starts as
/// no start, and a missing record of `gh` as no request.
pub fn fetch(body: &str, token: &str) -> (Run, Transcript) {
    fetch_under(scratch_root(), body, token)
}

/// `fetch_under` is [`fetch`] with its scratch tree under `root`. The tree's paths reach the child
/// in its environment and its working directory, as the file system holds them.
pub fn fetch_under(root: &Path, body: &str, token: &str) -> (Run, Transcript) {
    let args = ["--noprofile", "--norc", "-eo", "pipefail", "-c", body];
    let env = [
        ("GH_TOKEN", token),
        ("BASE_REF", BASE_REF),
        ("HEAD_SHA", HEAD_SHA),
    ];
    step_under(root, |_| args.map(OsString::from).into(), &env)
}

/// `first_step` runs `body` as `bash -e <file>`, as the hosted runner starts a step that names no
/// `shell`: it writes `body` as the plain file `step.sh` of the scratch tree, beside the tree's
/// `bin/`, and hands `bash` the one option `-e` and that file's path, so `bash` runs the body as a
/// script. The child gets the environment of [`fetch`] with the two entries of the first step's
/// `env`, `BASE_BRANCH` as `base` and `DEFAULT_BRANCH` as `default`, in place of the diff step's
/// `GH_TOKEN`, `BASE_REF` and `HEAD_SHA`, so each process that the body starts inherits both names.
pub fn first_step(body: &str, base: &str, default: &str) -> (Run, Transcript) {
    let env = [("BASE_BRANCH", base), ("DEFAULT_BRANCH", default)];
    let script = |tree: &Path| {
        let file = tree.join("step.sh");
        write(&file, body);
        vec![OsString::from("-e"), file.into_os_string()]
    };
    step_under(scratch_root(), script, &env)
}

/// What one run of the post step's body starts from.
#[derive(Clone, Copy)]
pub struct Post<'a> {
    /// The `summary` field of the structured output.
    pub summary: &'a str,
    pub job_token: &'a str,
    pub model_token: &'a str,
    /// The text of `scripts/tool.sh` in the fetched tree.
    pub launcher: &'a str,
    /// One variable that a stand-in reads, as `GIT_FAILS` or `REACHED`, and its value.
    pub switch: (&'a str, &'a str),
}

/// A run that no stand-in fails, under two made-up tokens of a shape that no rule of the filter knows.
pub const POST: Post = Post {
    summary: "No new issues found.",
    job_token: "made-up-job-token",
    model_token: "made-up-model-token",
    launcher: LAUNCHER,
    switch: ("REACHED", ""),
};

/// `post_step` runs `body` as [`first_step`] does, with the entries of the post step's `env` in the
/// place of the first step's. The body starts in the directory `checkout` of the scratch tree, the job's
/// workspace, so a directory that it makes there shows by its path. `BINARY` names the built binary of
/// this crate, which [`LAUNCHER`] starts.
pub fn post_step(body: &str, post: &Post) -> (Run, Transcript) {
    let summary = json::text(&Value::String(post.summary.into()));
    let output = format!(r#"{{"summary":{summary}}}"#);
    let env = [
        ("GH_TOKEN", post.job_token),
        ("MODEL_TOKEN", post.model_token),
        ("STRUCTURED_OUTPUT", &output),
        ("PR_NUMBER", NUMBER),
        ("GITHUB_WORKFLOW_SHA", WORKFLOW_SHA),
        ("LAUNCHER", post.launcher),
        ("BINARY", env!("CARGO_BIN_EXE_kestrike-tools")),
        post.switch,
    ];
    let script = |tree: &Path| {
        let file = tree.join("step.sh");
        write(&file, &format!("mkdir checkout\ncd checkout\n{body}"));
        vec![OsString::from("-e"), file.into_os_string()]
    };
    step_under(scratch_root(), script, &env)
}

/// `step_under` makes a scratch tree under `root` and runs `bash` in it, as [`fetch`] states, with
/// the arguments that `args` returns for the tree's path. `args` runs once, before `bash` starts, so
/// a file that it writes into the tree stands there for the child. `env` holds the entries of the
/// step's own `env`, and a variable of the harness stands over an entry of its name.
fn step_under(
    root: &Path,
    args: impl FnOnce(&Path) -> Vec<OsString>,
    env: &[(&str, &str)],
) -> (Run, Transcript) {
    let scratch = Tree::under(root);
    let root = scratch.path();
    let binaries = root.join("bin");
    directory(&binaries);
    let info = root.join("info");
    directory(&info);
    executable(&binaries.join("gh"), &gh());
    executable(&binaries.join("git"), GIT);
    executable(&binaries.join("timeout"), TIMEOUT);
    let path = on_path(&binaries);
    for name in ["gh", "git", "timeout"] {
        first(&binaries, &path, name);
    }
    let record = root.join("git-calls");
    let asked = root.join("gh-calls");
    let mut command = Command::new("bash");
    command
        .args(args(root))
        .current_dir(root)
        .env_clear()
        .envs(env.iter().copied())
        .env("PATH", path)
        .env("GITHUB_REPOSITORY", REPO)
        .env("GITHUB_SERVER_URL", "https://github.com")
        .env("RUNNER_TEMP", root)
        .env("GH_CALLS", &asked)
        .env("GIT_CALLS", &record)
        .env("GIT_INFO", &info);
    let run = decoded(bounded(command, LIMIT));
    let requests = match fs::read_to_string(&asked) {
        Ok(lines) => lines.lines().map(str::to_owned).collect(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => panic!("{}: {error}", asked.display()),
    };
    let recorded = fs::read(&record);
    let recorded = recorded.map_err(|error| format!("{}: {error}", record.display()));
    let marks = root.join("git-calls.started");
    let started = match fs::read(&marks) {
        Ok(marks) => marks.len(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => 0,
        Err(error) => panic!("{}: {error}", marks.display()),
    };
    let posted = root.join("gh-calls.body");
    let posted = match fs::read(&posted) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => panic!("{}: {error}", posted.display()),
    };
    let transcript = Transcript {
        record: recorded,
        started,
        requests,
        posted,
        tree: root.to_path_buf(),
    };
    (run, transcript)
}

/// The `jq` stand-in answers the call `-rs <program> <file>` on a regular file: it prints `$JQ_LINE`
/// where that variable is set, and exits 2 with empty output where it is unset. It exits 1 for any
/// other arguments.
const JQ: &str = "#!/bin/sh\n\
[ \"$#\" -eq 3 ] && [ \"$1\" = -rs ] && [ -f \"$3\" ] || exit 1\n\
[ \"${JQ_LINE+set}\" = set ] || exit 2\n\
printf '%s\\n' \"$JQ_LINE\"\n";

/// The state of the execution file for one run of the class step's body.
#[derive(Clone, Copy, Debug)]
pub enum Execution {
    Missing,
    /// A file that the `jq` stand-in fails on.
    Unreadable,
    /// A file for which the `jq` stand-in prints this line.
    Read(&'static str),
}

/// `classed` runs `body` as `bash -e <file>`, the form in which a Linux runner of GitHub Actions
/// starts a step that names no shell, with the body as the file `step.sh` of a scratch tree and
/// the `jq` stand-in first on `PATH`. `RUNNER_TEMP`, `EXECUTION_FILE`, `GITHUB_OUTPUT` and
/// `GITHUB_STEP_SUMMARY` name paths in the scratch tree. `Execution::Read(line)` sets `JQ_LINE` to
/// `line`. `classed` returns the run and the text of the output file.
pub fn classed(body: &str, execution: Execution) -> (Run, String) {
    let scratch = Tree::new();
    let root = scratch.path();
    let binaries = root.join("bin");
    directory(&binaries);
    executable(&binaries.join("jq"), JQ);
    let path = on_path(&binaries);
    first(&binaries, &path, "jq");
    let file = root.join("execution.json");
    let (output, summary) = (root.join("output"), root.join("summary"));
    write(&output, "");
    write(&summary, "");
    let step = root.join("step.sh");
    write(&step, body);
    let mut command = Command::new("bash");
    command
        .arg("-e")
        .arg(&step)
        .current_dir(root)
        .env_clear()
        .env("PATH", path)
        .env("RUNNER_TEMP", root)
        .env("EXECUTION_FILE", &file)
        .env("GITHUB_OUTPUT", &output)
        .env("GITHUB_STEP_SUMMARY", &summary);
    match execution {
        Execution::Missing => {}
        Execution::Unreadable => write(&file, ""),
        Execution::Read(line) => {
            write(&file, "");
            command.env("JQ_LINE", line);
        }
    }
    let run = decoded(bounded(command, LIMIT));
    (run, read(&output))
}

/// The entry at `chaos/READINESS.md` ahead of a render.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Claim {
    /// A file that holds `old\n`.
    Plain,
    /// A link to the file `target.md`.
    Link,
    /// An empty directory.
    Directory,
}

/// `tree` builds a scratch tree that holds `chaos/tools/validate_contract.py`, the file `target.md` with
/// `target\n`, the file `staged.md` with `staged\n`, a link `chaos/READINESS.md.new` to `staged.md`,
/// `claim` at `chaos/READINESS.md`, the `python3` stand-in under `bin/` and the stand-in of
/// `scripts/tool.sh`.
pub fn tree(claim: Claim) -> Tree {
    tree_under(scratch_root(), claim)
}

/// `tree_under` is [`tree`] with the scratch tree under `root`.
pub fn tree_under(root: &Path, claim: Claim) -> Tree {
    let scratch = Tree::under(root);
    let root = scratch.path();
    directory(&root.join("chaos/tools"));
    write(&root.join("chaos/tools/validate_contract.py"), "");
    let binaries = root.join("bin");
    directory(&binaries);
    executable(&binaries.join("python3"), PYTHON);
    directory(&root.join("scripts"));
    write(&root.join("scripts/tool.sh"), TOOL);
    let entry = root.join("chaos/READINESS.md");
    let (target, staged) = (root.join("target.md"), root.join("staged.md"));
    write(&target, "target\n");
    write(&staged, "staged\n");
    let link = |to: &Path, at: &Path| {
        std::os::unix::fs::symlink(to, at)
            .unwrap_or_else(|error| panic!("{}: {error}", at.display()));
    };
    link(&staged, &root.join("chaos/READINESS.md.new"));
    match claim {
        Claim::Link => link(&target, &entry),
        Claim::Directory => {
            fs::create_dir(&entry).unwrap_or_else(|error| panic!("{}: {error}", entry.display()))
        }
        Claim::Plain => write(&entry, "old\n"),
    }
    scratch
}

/// `render` runs `script` as `bash -c <script>` in `tree` with the tree's `bin/` first on `PATH`. The
/// child gets `PATH`, `FAIL` as `1` or `0`, and no other variable of the test process: noninteractive
/// `bash` would run the file a caller's `BASH_ENV` names ahead of the script, take the shell options
/// of a caller's `SHELLOPTS` and `BASHOPTS`, and define each function a caller exports, which then
/// runs in place of the program of its name on `PATH`.
pub fn render(tree: &Tree, script: &str, fail: bool) -> Run {
    let caller = std::env::var_os("PATH").expect("the test process has a PATH");
    render_from(tree, script, fail, &caller)
}

/// `render_from` is [`render`] with `caller` in the place of the test process's `PATH`.
pub fn render_from(tree: &Tree, script: &str, fail: bool, caller: &OsStr) -> Run {
    let root = tree.path();
    let binaries = root.join("bin");
    let path = ahead_of(&binaries, caller);
    first(&binaries, &path, "python3");
    let mut command = Command::new("bash");
    command
        .args(["-c", script])
        .current_dir(root)
        .env_clear()
        .env("FAIL", if fail { "1" } else { "0" })
        .env("PATH", path);
    decoded(bounded(command, LIMIT))
}
