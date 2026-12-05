//! Each of the two `bash` cases builds its tree in a [`Scratch`] of its own, writes each stand-in with
//! [`executable`] and starts the child under [`bounded`], which gives the child the null device as
//! standard input, pipes for both output streams and a process group of its own.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use kestrike_tools::text::newlines;

use crate::restart::{bounded, executable};

use super::workflow::{BASE_SHA, HEAD_SHA, REPO};
use super::{Scratch, directory, write};

/// The longest run of a child, on the monotonic clock.
const LIMIT: Duration = Duration::from_secs(120);

const GH: &str = "#!/bin/sh\nprintf \"%s\\n\" \"$BASE_SHA\"\n";

/// The `git` stand-in appends one record a call to `$GIT_CALLS`: a line `call`, a line `arg <hex>` for
/// each argument, a line `config <hex>` that holds the NUL-terminated entries of its environment whose
/// names start with `GIT_CONFIG_`, and a line `end`. The stand-in hex-encodes each value, so a line feed
/// or a carriage return inside it stays inside its line. It builds the record in files named for its own
/// process id and appends it with one `cat`. It exits 1 before it appends the record if `env` or `od`
/// fails, `grep` returns a status other than 0 or 1, or the hex length differs from twice the byte count.
/// It exits 1 after the record if it receives no argument. It prints `$GIT_INFO` for `rev-parse`.
const GIT: &str = "#!/bin/sh\n\
own=\"$GIT_CALLS.$$\"\n\
hex() { od -An -v -tx1 > \"$own.hex\" || return 1; tr -d ' \\n' < \"$own.hex\"; }\n\
sized() { [ \"${#1}\" -eq \"$((2 * $2))\" ]; }\n\
env -0 > \"$own.env\" || exit 1\n\
grep -z '^GIT_CONFIG_' \"$own.env\" > \"$own.config\" || [ \"$?\" -eq 1 ] || exit 1\n\
config=$(hex < \"$own.config\") || exit 1\n\
sized \"$config\" \"$(wc -c < \"$own.config\")\" || exit 1\n\
printf 'call\\n' > \"$own.record\" || exit 1\n\
for arg in \"$@\"; do\n\
  value=$(printf '%s' \"$arg\" | hex) || exit 1\n\
  sized \"$value\" \"$(printf '%s' \"$arg\" | wc -c)\" || exit 1\n\
  printf 'arg %s\\n' \"$value\" >> \"$own.record\" || exit 1\n\
done\n\
printf 'config %s\\nend\\n' \"$config\" >> \"$own.record\" || exit 1\n\
cat \"$own.record\" >> \"$GIT_CALLS\" || exit 1\n\
rm -f -- \"$own.env\" \"$own.config\" \"$own.hex\" \"$own.record\" || exit 1\n\
[ \"$#\" -gt 0 ] || exit 1\n\
if [ \"$1\" = rev-parse ]; then printf '%s\\n' \"$GIT_INFO\"; fi\n";

/// The `python3` stand-in passes over its leading options and exits as the interpreter does where its
/// script operand names no readable regular file: 1 for a directory, 2 otherwise, with nothing on its
/// standard output. With no operand, the stand-in exits 0 silently. If the operand names a readable
/// regular file other than the one `$VALIDATOR` names, the stand-in exits 1. For the readable validator,
/// it prints `rendered` and exits with `${FAIL-0}`, 0 where `FAIL` is unset.
const PYTHON: &str = "#!/bin/sh\n\
while [ \"$#\" -gt 0 ]; do\n\
  case $1 in -?*) shift ;; *) break ;; esac\n\
done\n\
[ \"$#\" -gt 0 ] || exit 0\n\
if [ -d \"$1\" ]; then echo \"python3: can't find '__main__' module in '$1'\" >&2; exit 1; fi\n\
if [ ! -f \"$1\" ] || [ ! -r \"$1\" ]; then echo \"python3: can't open file '$1'\" >&2; exit 2; fi\n\
if [ ! \"$1\" -ef \"$VALIDATOR\" ]; then echo \"python3: '$1' runs no validator\" >&2; exit 1; fi\n\
echo rendered\n\
exit \"${FAIL-0}\"\n";

/// One call of the `git` stand-in.
#[derive(Debug, PartialEq, Eq)]
pub struct Call {
    pub argv: Vec<String>,
    pub config: BTreeMap<String, String>,
}

/// A child's exit code and its two streams, each decoded as UTF-8 with `\r\n` and `\r` read as `\n`.
#[derive(Debug)]
pub struct Run {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// # Panics
///
/// `decoded` panics where a stream holds bytes outside UTF-8.
fn decoded(output: std::process::Output) -> Run {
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

fn utf8(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap_or_else(|error| panic!("a recorded value is no UTF-8: {error}"))
}

/// `calls` parses the `git` stand-in's record: each call is `call`, its `arg` lines, one `config` line
/// and `end`. Every line ends with `\n`. An empty record yields no calls.
///
/// # Panics
///
/// `calls` panics if lines appear out of order, a value fails to decode to valid UTF-8 from pairs of
/// lowercase hexadecimal digits, an entry of `config` lacks its `=` or its NUL, or a name stands twice in
/// one call.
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
    let mut lines = body.split('\n').filter(|_| !record.is_empty()).peekable();
    while let Some(line) = lines.next() {
        assert_eq!(line, "call", "a record starts with `call`");
        let mut argv = Vec::new();
        while let Some(value) = lines.peek().and_then(|line| line.strip_prefix("arg ")) {
            argv.push(utf8(unhex(value)));
            lines.next();
        }
        let entries = lines.next().and_then(|line| line.strip_prefix("config "));
        let entries = unhex(entries.expect("a `config` line follows the arguments"));
        let mut config = BTreeMap::new();
        let terminated = entries.strip_suffix(b"\0").unwrap_or_else(|| {
            assert!(
                entries.is_empty(),
                "an entry ends without its NUL: {entries:?}"
            );
            b""
        });
        for entry in terminated
            .split(|&byte| byte == 0)
            .filter(|_| !terminated.is_empty())
        {
            let entry = utf8(entry.to_vec());
            let (name, value) = entry.split_once('=').expect("an entry holds `=`");
            let earlier = config.insert(name.to_owned(), value.to_owned());
            assert!(earlier.is_none(), "{name} stands twice in one call");
        }
        assert_eq!(lines.next(), Some("end"), "a record ends with `end`");
        calls.push(Call { argv, config });
    }
    calls
}

/// # Panics
///
/// `binaries` holds a `:`, which would cut it into two entries of `PATH`.
pub fn on_path(binaries: &Path) -> OsString {
    let path = std::env::var_os("PATH").expect("the test process has a PATH");
    let entries = std::iter::once(binaries.to_path_buf()).chain(std::env::split_paths(&path));
    std::env::join_paths(entries)
        .unwrap_or_else(|error| panic!("{} stands on no PATH: {error}", binaries.display()))
}

/// `fetch` runs `body` as `bash --noprofile --norc -eo pipefail -c <body>` in a scratch tree with the
/// `gh` and `git` stand-ins first on `PATH`. The child gets the test process's environment less each
/// `GIT_CONFIG_*` variable, with the variables of the workflow's step set to one pull request and
/// `GH_TOKEN` to `token`. `fetch` returns the child's run and the `git` stand-in's record, or the error of
/// its read.
pub fn fetch(body: &str, token: &str) -> (Run, Result<Vec<u8>, String>) {
    let scratch = Scratch::new();
    let root = scratch.path();
    let binaries = root.join("bin");
    directory(&binaries);
    let info = root.join("info");
    directory(&info);
    executable(&binaries.join("gh"), GH);
    executable(&binaries.join("git"), GIT);
    let record = root.join("git-calls");
    let mut command = Command::new("bash");
    command
        .args(["--noprofile", "--norc", "-eo", "pipefail", "-c", body])
        .current_dir(root);
    for (name, _) in std::env::vars_os() {
        if name.as_encoded_bytes().starts_with(b"GIT_CONFIG_") {
            command.env_remove(name);
        }
    }
    command
        .env("PATH", on_path(&binaries))
        .env("GH_TOKEN", token)
        .env("GITHUB_REPOSITORY", REPO)
        .env("GITHUB_SERVER_URL", "https://github.com")
        .env("BASE_SHA", BASE_SHA)
        .env("HEAD_SHA", HEAD_SHA)
        .env("RUNNER_TEMP", root)
        .env("GIT_CALLS", &record)
        .env("GIT_INFO", &info);
    let run = decoded(bounded(command, LIMIT));
    let recorded = fs::read(&record);
    let recorded = recorded.map_err(|error| format!("{}: {error}", record.display()));
    (run, recorded)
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
/// `claim` at `chaos/READINESS.md` and the `python3` stand-in under `bin/`.
pub fn tree(claim: Claim) -> Scratch {
    let scratch = Scratch::new();
    let root = scratch.path();
    directory(&root.join("chaos/tools"));
    write(&root.join("chaos/tools/validate_contract.py"), "");
    let binaries = root.join("bin");
    directory(&binaries);
    executable(&binaries.join("python3"), PYTHON);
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

pub fn render(tree: &Scratch, script: &str, fail: bool) -> Run {
    let root = tree.path();
    let mut command = Command::new("bash");
    command
        .args(["-c", script])
        .current_dir(root)
        .env("FAIL", if fail { "1" } else { "0" })
        .env("PATH", on_path(&root.join("bin")))
        .env("VALIDATOR", root.join("chaos/tools/validate_contract.py"));
    decoded(bounded(command, LIMIT))
}
