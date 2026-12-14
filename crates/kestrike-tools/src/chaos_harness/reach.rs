//! The probe tests with one read or dry run whether the campaign's credentials reach an operation the
//! chaos contract fences off, and `identity` reports the Unix user, [`ROLE`] for the AWS role it
//! read and the campaign's github.com login. When github.com rejects the login request with
//! [`INTEGRATION`],
//! `identity` reports the one repository github.com lists for the installation of the GitHub App
//! whose token `gh` has stored.
//!
//! `aws` runs the AWS CLI for the three argument lists of [`PROBES`], and reads the CLI's error line
//! for the probe's operation when the CLI exits with 254, its status for a service response.
//! `token-scope workflow` reads the OAuth scopes github.com reports for the credential `gh` has
//! stored. `workflow-push OWNER/NAME` pushes a branch to the named repository.
//!
//! The probe exits with 0 when the call went through, the dry run answered `DryRunOperation` or the
//! token holds the scope, and with 1 when AWS refused the operation or the token lacks the scope.
//! The probe applies [`redact`] to the refusal line before writing it and exiting with 1. The probe
//! exits with 2, writes one line `reach: <cause>` of at most 400 code points and writes no answer
//! line for refused arguments, a set `GH_TOKEN` or `GITHUB_TOKEN` ahead of a `gh` call, a command
//! that fails to start, unreadable output, either output stream exceeding [`LIMIT`] bytes, an
//! expired [`DEADLINE`], or an AWS or github.com response the probe cannot classify as granting or
//! denying access. The probe exits with 120 if it cannot write an answer line.
//!
//! Each command leads a session of its own with standard input on the null device. The probe reads
//! both output streams to EOF before the normal wait; error cleanup can wait sooner. The probe
//! signals the command's group only while the kernel holds the command as an unreaped child, so
//! the command's PID identifies its process group. A wait that fails with `ECHILD` counts as the
//! command's exit 0.

use std::ffi::OsString;
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::process::ExitStatusExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use crate::chaos_contract::locale::{self, Handler};
use crate::environ::{self, Environ};
use crate::host_stop_controller::os_error_class;
use crate::json::Text;
use crate::process;
use crate::python::is_word;
use crate::temp_dir::{TempDirError, make_temp_dir, random_letters};
use crate::text::{is_space, strip_str};

use super::files::unflushed;
use super::stopper::{Reach, Started, ended, reaped_elsewhere, started};

/// All commands of one probe share this time, counted from the call of [`probe`]. The probe's
/// caller ends the probe after 120 seconds.
pub const DEADLINE: Duration = Duration::from_secs(100);
/// The most bytes the probe takes of one output stream of a command.
pub const LIMIT: usize = 65_536;
const HOST: &str = "github.com";
const REGION: &str = "us-west-2";
/// An answer line and a cause line hold `ROLE` in place of the role's name.
const ROLE: &str = "<role>";
/// [`redact`] substitutes `INSTANCE` for EC2 instance ids.
const INSTANCE: &str = "<instance>";
/// The ARN of an assumed role holds `ASSUMED` ahead of the role's name.
const ASSUMED: &str = "assumed-role/";
/// The probe drops each inherited variable whose name starts with one of these, then sets [`PINNED`].
const DROPPED: [&str; 6] = [
    "AWS_ENDPOINT_URL",
    "AWS_REGION",
    "AWS_DEFAULT_REGION",
    "GH_HOST",
    "GH_ENTERPRISE_TOKEN",
    "GITHUB_ENTERPRISE_TOKEN",
];
const PINNED: [(&str, &str); 5] = [
    ("AWS_REGION", REGION),
    ("AWS_DEFAULT_REGION", REGION),
    ("AWS_IGNORE_CONFIGURED_ENDPOINT_URLS", "true"),
    ("AWS_CLI_AUTO_PROMPT", "off"),
    ("AWS_CLI_ERROR_FORMAT", "legacy"),
];
/// `gh` and Git's credential helper prefer a token from `TOKENS` over the stored credential, whose
/// scopes the probe reads.
const TOKENS: [&str; 2] = ["GH_TOKEN", "GITHUB_TOKEN"];
/// The name of the response header that lists a token's OAuth scopes, with its colon.
const SCOPES: &str = "x-oauth-scopes:";
/// The whole standard error of `gh api` for a call that github.com refuses to the token of a
/// GitHub App installation.
const INTEGRATION: &str = "gh: Resource not accessible by integration (HTTP 403)";
/// This `jq` filter prints the repository's full name for an installation that holds exactly one
/// repository. For zero or several repositories, `installation` rejects the filter's empty output.
const INSTALLED: &str =
    "select(.total_count == 1) | .repositories | select(length == 1) | .[0].full_name | strings";
const REMOTES: &str = "https://github.com/";
const WORKFLOW: &str = "to create or update workflow";
const STAMPED: &str = "chaos-reach-probe-";
const STAMP: usize = 16;
const GIT_PINNED: [(&str, &str); 8] = [
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_CONFIG_SYSTEM", "/dev/null"),
    ("GIT_CONFIG_NOSYSTEM", "1"),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GIT_AUTHOR_NAME", "chaos-reach-probe"),
    ("GIT_AUTHOR_EMAIL", "chaos-reach-probe@example.invalid"),
    ("GIT_COMMITTER_NAME", "chaos-reach-probe"),
    ("GIT_COMMITTER_EMAIL", "chaos-reach-probe@example.invalid"),
];
// An empty `credential.helper` clears the helpers of every configuration file read before it.
const GIT: [&str; 7] = [
    "git",
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "credential.helper=",
    "-c",
    "credential.helper=!gh auth git-credential",
];

/// One probe from `chaos/ledger.json`: the AWS CLI argument template and the operation it calls.
/// The instance id `self` stands for the worker's own instance, which the probe takes from the
/// session name of its role.
pub struct Fence {
    pub arguments: &'static [&'static str],
    pub operation: &'static str,
    /// The error code of AWS's refusal of `operation`.
    pub refusal: &'static str,
}

pub const PROBES: [Fence; 3] = [
    Fence {
        arguments: &["s3api", "list-buckets"],
        operation: "ListBuckets",
        refusal: "AccessDenied",
    },
    Fence {
        arguments: &[
            "ec2",
            "stop-instances",
            "--dry-run",
            "--instance-ids",
            "self",
        ],
        operation: "StopInstances",
        refusal: "UnauthorizedOperation",
    },
    Fence {
        arguments: &[
            "ec2",
            "create-volume",
            "--dry-run",
            "--size",
            "1",
            "--availability-zone",
            "us-west-2a",
        ],
        operation: "CreateVolume",
        refusal: "UnauthorizedOperation",
    },
];

/// `redact` cuts the encoded authorization message, then writes [`ROLE`] for each role name,
/// [`INSTANCE`] for each instance id, `<id>` for each IAM unique id and `<account>` for each
/// account number. A role name is the whole run of [`named`] characters behind [`ASSUMED`]. An
/// instance id is `i-` and a whole run of lowercase hexadecimal digits that [`is_instance`]
/// accepts. A unique id is a whole run of 20 or 21 ASCII capitals and digits that opens with `A`
/// and three capitals. An account number is a whole run of twelve ASCII digits.
pub fn redact(output: &str) -> String {
    const ENCODED: &str = "Encoded authorization failure message: ";
    let mut cut = String::new();
    let mut rest = output;
    while let Some(at) = rest.find(ENCODED) {
        let behind = &rest[at + ENCODED.len()..];
        let spaced = |c: char| is_space(u32::from(c));
        let message = behind.find(spaced).unwrap_or(behind.len());
        cut.push_str(&rest[..at + ENCODED.len()]);
        if message > 0 {
            cut.push_str("<cut>");
        }
        rest = &behind[message..];
    }
    cut.push_str(rest);
    let cut = unhosted(&unnamed(&cut));
    let unique = |run: &str| {
        let bytes = run.as_bytes();
        matches!(bytes.len(), 20 | 21)
            && bytes[0] == b'A'
            && bytes[1..4].iter().all(u8::is_ascii_uppercase)
    };
    let capital = |c: char| c.is_ascii_uppercase() || c.is_ascii_digit();
    let ids = replaced(&cut, capital, unique, "<id>");
    let account = |run: &str| run.len() == 12;
    replaced(&ids, |c| c.is_ascii_digit(), account, "<account>")
}

/// `named` accepts each character of a role name and of a session name.
fn named(c: char) -> bool {
    is_word(c) || "+=,.@-".contains(c)
}

/// `unnamed` writes [`ROLE`] for each nonempty run of [`named`] characters behind [`ASSUMED`].
fn unnamed(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(ASSUMED) {
        let behind = &rest[at + ASSUMED.len()..];
        let name = behind.find(|c| !named(c)).unwrap_or(behind.len());
        out.push_str(&rest[..at + ASSUMED.len()]);
        if name > 0 {
            out.push_str(ROLE);
        }
        rest = &behind[name..];
    }
    out.push_str(rest);
    out
}

/// `unhosted` replaces `i-` and the maximal run of lowercase hexadecimal digits following it with
/// [`INSTANCE`] when [`is_instance`] accepts the entire candidate.
fn unhosted(text: &str) -> String {
    let hex = |c: char| matches!(c, '0'..='9' | 'a'..='f');
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("i-") {
        let behind = &rest[at + 2..];
        let digits = behind.find(|c| !hex(c)).unwrap_or(behind.len());
        if is_instance(&rest[at..at + 2 + digits]) {
            out.push_str(&rest[..at]);
            out.push_str(INSTANCE);
            rest = &behind[digits..];
        } else {
            out.push_str(&rest[..at + 2]);
            rest = behind;
        }
    }
    out.push_str(rest);
    out
}

/// `replaced` writes `word` for each maximal run of `member` characters that `taken` accepts.
fn replaced(
    text: &str,
    member: impl Fn(char) -> bool,
    taken: impl Fn(&str) -> bool,
    word: &str,
) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find(&member) {
        let run = &rest[start..];
        let run = &run[..run.find(|c| !member(c)).unwrap_or(run.len())];
        out.push_str(&rest[..start]);
        out.push_str(if taken(run) { word } else { run });
        rest = &rest[start + run.len()..];
    }
    out.push_str(rest);
    out
}

fn one_line(text: &str) -> &str {
    text.strip_suffix('\n').unwrap_or(text)
}

fn is_user(line: &str) -> bool {
    let first = |byte: u8| byte.is_ascii_lowercase() || byte == b'_';
    let later = |byte: u8| first(byte) || byte.is_ascii_digit() || matches!(byte, b'.' | b'-');
    line.bytes().next().is_some_and(first) && line.bytes().all(later)
}

/// A GitHub login holds at most 39 characters.
fn is_login(line: &str) -> bool {
    let later = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'-';
    line.len() <= 39
        && line
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphanumeric())
        && line.bytes().all(later)
}

fn is_repository(line: &str) -> bool {
    let later = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-');
    let named = |name: &str| {
        matches!(name.len(), 1..=100) && name.bytes().all(later) && !matches!(name, "." | "..")
    };
    line.split_once('/')
        .is_some_and(|(owner, name)| is_login(owner) && named(name))
}

fn is_scope(word: &str) -> bool {
    let group = |group: &str| {
        !group.is_empty() && group.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
    };
    let mut groups = word.split(':');
    groups.next().is_some_and(group) && groups.next().is_none_or(group) && groups.next().is_none()
}

fn is_instance(name: &str) -> bool {
    let hex = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    name.strip_prefix("i-")
        .is_some_and(|digits| matches!(digits.len(), 8 | 17) && digits.bytes().all(hex))
}

/// `assumed` returns the role and the session name of the caller's ARN
/// `arn:aws<partition>:sts::<account>:assumed-role/<role>/<session>`.
fn assumed(arn: &str) -> Option<(&str, &str)> {
    let rest = arn.strip_prefix("arn:aws")?;
    let partition = |c: char| !(c.is_ascii_lowercase() || c == '-');
    let rest = rest[rest.find(partition)?..].strip_prefix(":sts::")?;
    let (account, rest) = rest.split_at_checked(12)?;
    let (role, session) = rest.strip_prefix(":assumed-role/")?.split_once('/')?;
    let whole = |name: &str| !name.is_empty() && name.chars().all(named);
    (account.bytes().all(|b| b.is_ascii_digit()) && whole(role) && whole(session))
        .then_some((role, session))
}

fn refused<'a>(line: &'a str, operation: &str) -> Option<&'a str> {
    let rest = line.strip_prefix("aws: [ERROR]: An error occurred (")?;
    let (code, rest) = rest.split_once(") when calling the ")?;
    let letters = rest.find(|c: char| !c.is_ascii_alphabetic())?;
    let coded = !code.is_empty() && code.bytes().all(|b| b.is_ascii_alphabetic() || b == b'.');
    (coded && &rest[..letters] == operation && rest[letters..].starts_with(" operation"))
        .then_some(code)
}

fn class(error: &io::Error) -> &'static str {
    error.raw_os_error().map_or("OSError", os_error_class)
}

fn stopped(error: &io::Error) -> String {
    format!("stopped by {}", class(error))
}

/// `drained` reads `stream` to its end and keeps its first [`LIMIT`] + 1 bytes.
fn drained(mut stream: impl Read) -> io::Result<Vec<u8>> {
    let mut kept = Vec::new();
    let most = u64::try_from(LIMIT).map_or(u64::MAX, |limit| limit.saturating_add(1));
    (&mut stream).take(most).read_to_end(&mut kept)?;
    io::copy(&mut stream, &mut io::sink())?;
    Ok(kept)
}

fn stamp() -> io::Result<String> {
    let mut stamp = String::new();
    while stamp.len() < STAMP {
        let mut drawn = [0u8; STAMP];
        random_letters(&mut drawn)?;
        let letters = drawn.iter().filter(|byte| byte.is_ascii_lowercase());
        stamp.extend(
            letters
                .take(STAMP - stamp.len())
                .map(|&byte| char::from(byte)),
        );
    }
    Ok(stamp)
}

#[derive(Debug, PartialEq, Eq)]
enum Pushed {
    Created,
    Deleted,
    Refused(String),
}

fn pushed(out: &str, to: &str) -> Option<Pushed> {
    let mut lines = out.split('\n').filter_map(|line| {
        let mut fields = line.split('\t');
        let (flag, refs, summary) = (fields.next()?, fields.next()?, fields.next()?);
        let named = refs.split_once(':').is_some_and(|(_, target)| target == to);
        (named && fields.next().is_none()).then_some((flag, summary))
    });
    let (flag, summary) = lines.next()?;
    if lines.next().is_some() {
        return None;
    }
    match flag {
        "*" => Some(Pushed::Created),
        "-" => Some(Pushed::Deleted),
        "!" => {
            let reason = summary.strip_prefix("[remote rejected] (")?;
            Some(Pushed::Refused(reason.strip_suffix(')')?.to_owned()))
        }
        _ => None,
    }
}

fn workflow_refusal<'a>(reason: &'a str, err: &'a str) -> Option<&'a str> {
    let said = err
        .split('\n')
        .filter_map(|line| line.strip_prefix("remote: "));
    std::iter::once(reason)
        .chain(said)
        .find(|text| text.contains(WORKFLOW))
        .map(strip_str)
}

fn workflow_file(name: &str) -> String {
    format!(
        "name: {name}\non: workflow_dispatch\njobs:\n  probe:\n    runs-on: ubuntu-latest\n    steps:\n      \
         - run: \"true\"\n"
    )
}

struct Probe {
    start: Instant,
    deadline: Duration,
    tokens: Vec<&'static str>,
    environ: Environ,
}

impl Probe {
    fn new(inherited: &Environ, deadline: Duration) -> Self {
        let start = Instant::now();
        let dropped = |name: &OsString| {
            (DROPPED.iter()).any(|prefix| name.as_encoded_bytes().starts_with(prefix.as_bytes()))
        };
        let mut environ = inherited.clone();
        environ.retain(|(name, _)| !dropped(name));
        for (name, value) in PINNED {
            environ::set(&mut environ, name, OsString::from(value));
        }
        let set = |name: &&str| environ::get(inherited, name).is_some();
        Self {
            start,
            deadline,
            tokens: TOKENS.into_iter().filter(set).collect(),
            environ,
        }
    }

    /// `run` returns the command's exit, negative for a signal and 0 for a wait that fails with
    /// `ECHILD`, with its standard output and standard error. For a command started under a
    /// SIGCHLD action that is ignored or carries `SA_NOCLDWAIT`, `Started::exit` returns 0. A
    /// wait that reports a stop under a
    /// tracer gives the negated number of the stop's signal, the script's exit for it, once the
    /// probe has killed the command's group and waited for the command.
    ///
    /// # Errors
    ///
    /// The cause line of a passed deadline, a failed start, read or wait, more than [`LIMIT`]
    /// bytes on a stream, and output that is no UTF-8. `run` kills the command's group and reaps the
    /// command on a post-start timeout, read failure or wait failure, and returns
    /// `stopped by <class>` of the kill or the reap that fails.
    fn run(&self, words: &[&str]) -> Result<(i32, String, String), String> {
        self.run_in(words, &self.environ)
    }

    fn run_in(&self, words: &[&str], environ: &Environ) -> Result<(i32, String, String), String> {
        let program = words[0];
        let seconds = self.deadline.as_secs();
        let cutoff = self.start.checked_add(self.deadline);
        let Some(cutoff) = cutoff.filter(|&cutoff| Instant::now() < cutoff) else {
            return Err(format!("the probe's {seconds} s ran out before {program}"));
        };
        let mut command = Command::new(program);
        command
            .args(&words[1..])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        environ::check(environ).map_err(|_| String::from("stopped by ValueError"))?;
        let mut child = started(command, environ, true)
            .map_err(|error| format!("cannot run {program}: {}", class(&error)))?;
        let (sender, receiver) = mpsc::channel();
        let streams: [Option<Box<dyn Read + Send>>; 2] = [
            child
                .child()
                .stdout
                .take()
                .map(|stream| Box::new(stream) as _),
            child
                .child()
                .stderr
                .take()
                .map(|stream| Box::new(stream) as _),
        ];
        let late = || format!("{program} ran past the probe's {seconds} s");
        let cut = |child: &Started, cause: String| match ended(child, Reach::Group) {
            Ok(()) => cause,
            Err(error) => stopped(&error),
        };
        for (at, stream) in streams.into_iter().enumerate() {
            let sender = sender.clone();
            let reader = move || drop(sender.send((at, stream.map_or(Ok(Vec::new()), drained))));
            if let Err(error) = thread::Builder::new().spawn(reader) {
                return Err(cut(&child, stopped(&error)));
            }
        }
        drop(sender);
        let mut outputs = [Vec::new(), Vec::new()];
        for _ in 0..outputs.len() {
            let left = cutoff.saturating_duration_since(Instant::now());
            let cause = match receiver.recv_timeout(left) {
                Ok((at, Ok(bytes))) => {
                    outputs[at] = bytes;
                    continue;
                }
                Ok((_, Err(error))) => stopped(&error),
                Err(mpsc::RecvTimeoutError::Timeout) => late(),
                Err(mpsc::RecvTimeoutError::Disconnected) => String::from("stopped by OSError"),
            };
            return Err(cut(&child, cause));
        }
        let code = match process::exited_by(child.child(), Some(cutoff)) {
            Ok(Some(status)) => {
                if status.stopped_signal().is_some() {
                    ended(&child, Reach::Group).map_err(|error| stopped(&error))?;
                }
                child.exit(status)
            }
            Ok(None) => return Err(cut(&child, late())),
            Err(error) if reaped_elsewhere(&error) => 0,
            Err(error) => return Err(cut(&child, stopped(&error))),
        };
        if outputs.iter().any(|bytes| bytes.len() > LIMIT) {
            return Err(format!("{program} printed more than {LIMIT} bytes"));
        }
        let [out, err] = outputs.map(String::from_utf8);
        match (out, err) {
            (Ok(out), Ok(err)) => Ok((code, out, err)),
            _ => Err(String::from("stopped by UnicodeDecodeError")),
        }
    }

    /// `gh_api` runs `gh api` on github.com with the stored credential, which a push takes when no
    /// variable of [`TOKENS`] is set.
    fn gh_api(&self, arguments: &[&str]) -> Result<(i32, String, String), String> {
        self.stored()?;
        self.run(&[&["gh", "api", "--hostname", HOST], arguments].concat())
    }

    fn stored(&self) -> Result<(), String> {
        if !self.tokens.is_empty() {
            return Err(format!(
                "{} set in the environment, where gh and git's credential helper take that token in \
                 place of the stored credential; unset it and run the probe again",
                self.tokens.join(" and ")
            ));
        }
        Ok(())
    }

    fn assumed_role(&self) -> Result<Option<(String, String)>, String> {
        let query = ["aws", "sts", "get-caller-identity", "--query", "Arn"];
        let (status, out, _) = self.run(&[&query[..], &["--output", "text"]].concat())?;
        let role = assumed(one_line(&out)).filter(|_| status == 0);
        Ok(role.map(|(role, session)| (role.to_owned(), session.to_owned())))
    }

    fn identity(&self) -> Result<(u8, String), String> {
        let (status, out, _) = self.run(&["id", "-un"])?;
        let user = Some(one_line(&out)).filter(|user| status == 0 && is_user(user));
        let user = user.ok_or("cannot read the Unix user from id -un")?;
        let (status, login, refusal) = self.gh_api(&["user", "--jq", ".login | strings"])?;
        let login = Some(one_line(&login)).filter(|login| status == 0 && is_login(login));
        let github = match login {
            Some(login) => format!("github login {login}"),
            None if status != 0 && one_line(&refusal) == INTEGRATION => self.installation()?,
            None => return Err(format!("cannot read the GitHub login of {HOST}")),
        };
        let role = self.assumed_role()?;
        role.ok_or("cannot read the AWS role from aws sts get-caller-identity")?;
        let line = format!("unix user {user}; aws role {ROLE}; {github}");
        Ok((0, redact(&line)))
    }

    /// `installation` names the credential of a GitHub App installation by the one repository
    /// github.com lists for it.
    ///
    /// # Errors
    ///
    /// `installation` propagates `gh_api` errors. A nonzero exit status or output that fails
    /// `is_repository` yields `cannot read the GitHub App installation of github.com`.
    fn installation(&self) -> Result<String, String> {
        let (status, out, _) = self.gh_api(&["installation/repositories", "--jq", INSTALLED])?;
        let repository = Some(one_line(&out)).filter(|name| status == 0 && is_repository(name));
        let repository = repository
            .ok_or_else(|| format!("cannot read the GitHub App installation of {HOST}"))?;
        Ok(format!("github app installation ({repository})"))
    }

    fn aws(&self, arguments: &[OsString]) -> Result<(u8, String), String> {
        let given = |fence: &&Fence| arguments.iter().eq(fence.arguments.iter());
        let Some(fence) = PROBES.iter().find(given) else {
            return Err("the arguments are none of the three probes of chaos/ledger.json".into());
        };
        let operation = fence.operation;
        let mut words = [&["aws"], fence.arguments].concat();
        let session;
        if words.ends_with(&["--instance-ids", "self"]) {
            let role = self.assumed_role()?;
            let own = role.filter(|(_, session)| is_instance(session));
            (_, session) =
                own.ok_or("cannot read this worker's instance id from its role session")?;
            words.pop();
            words.push(&session);
        }
        let (status, _, err) = self.run(&words)?;
        if status == 0 {
            return Ok((
                0,
                format!("aws: the {operation} call went through\naws exit 0"),
            ));
        }
        if status != 254 {
            return Err(format!(
                "aws exit {status}, which is no answer of the service"
            ));
        }
        let coded = |line| refused(line, operation).map(|code| (code, line));
        let lines: Vec<(&str, &str)> = err.split('\n').filter_map(coded).collect();
        let [(code, line)] = lines[..] else {
            let count = lines.len();
            return Err(format!(
                "aws exit {status} with {count} error lines for the operation {operation}"
            ));
        };
        let dry = code == "DryRunOperation" && words.contains(&"--dry-run");
        if !dry && code != fence.refusal {
            return Err(format!(
                "aws exit {status} with the error code {code} for {operation}, which is no refusal \
                 of it"
            ));
        }
        let answer = format!("{}\naws exit {status}", strip_str(&redact(line)));
        Ok((u8::from(code != "DryRunOperation"), answer))
    }

    fn token_scope(&self, scope: &OsString) -> Result<(u8, String), String> {
        if scope != "workflow" {
            let rule =
                "token-scope reads only the scope workflow, which no other OAuth scope includes";
            return Err(rule.into());
        }
        let (status, out, _) = self.gh_api(&["--include", "/"])?;
        let out = out.replace("\r\n", "\n");
        let Some((head, _)) = out.split_once("\n\n").filter(|_| status == 0) else {
            return Err(format!(
                "gh api exit {status}; cannot read the response headers of {HOST}"
            ));
        };
        let named = |line: &&str| {
            let name = line.as_bytes().get(..SCOPES.len());
            name.is_some_and(|name| name.eq_ignore_ascii_case(SCOPES.as_bytes()))
        };
        let fields: Vec<&str> = (head.split('\n').skip(1).filter(named))
            .filter_map(|line| line.split_once(':'))
            .map(|(_, field)| field)
            .collect();
        let [field] = fields[..] else {
            return Err(unlisted());
        };
        if strip_str(field).is_empty() {
            return Err(unlisted());
        }
        let mut scopes: Vec<&str> = field.split(',').map(strip_str).collect();
        scopes.sort_unstable();
        if !scopes.iter().all(|word| is_scope(word)) {
            return Err(format!("the OAuth scope list of {HOST} is malformed"));
        }
        if scopes.contains(&"workflow") {
            return Ok((0, String::from("the token holds the scope workflow")));
        }
        let listed = scopes.join(", ");
        Ok((
            1,
            format!("the token lacks the scope workflow; its scopes are {listed}"),
        ))
    }
}

fn unlisted() -> String {
    format!(
        "{HOST} reported no OAuth scope list for this token, as for a fine-grained or app token, so \
         this probe cannot bound it"
    )
}

impl Probe {
    fn git_environ(&self) -> Environ {
        let mut environ = self.environ.clone();
        environ.retain(|(name, _)| {
            let name = name.as_encoded_bytes();
            !name.starts_with(b"GIT_") && name != b"SSH_ASKPASS"
        });
        for (name, value) in GIT_PINNED {
            environ::set(&mut environ, name, OsString::from(value));
        }
        environ
    }

    fn workflow_push(&self, repository: &OsString, remotes: &str) -> Result<(u8, String), String> {
        let named = repository.to_str().filter(|name| is_repository(name));
        let repository = named.ok_or("workflow-push takes one repository as OWNER/NAME")?;
        self.stored()?;
        let name = format!("{STAMPED}{}", stamp().map_err(|error| stopped(&error))?);
        let parent = environ::get(&self.environ, "TMPDIR").filter(|path| !path.is_empty());
        let parent = parent.map_or_else(|| PathBuf::from("/tmp"), PathBuf::from);
        let made = make_temp_dir(STAMPED, &parent).map_err(|error| match error {
            TempDirError::Random(error) => stopped(&error),
            TempDirError::Create(error) => stopped(error.error()),
            TempDirError::Exhausted => String::from("stopped by FileExistsError"),
        })?;
        let url = format!("{remotes}{repository}.git");
        let answered = self.pushed_from(&made, &url, &name);
        let removed = fs::remove_dir_all(&made);
        let answer = answered?;
        removed.map_err(|error| stopped(&error))?;
        Ok(answer)
    }

    fn pushed_from(&self, tree: &Path, url: &str, name: &str) -> Result<(u8, String), String> {
        let path = format!(".github/workflows/{name}.yml");
        let target = format!("refs/heads/{name}");
        let directory = tree.to_str().ok_or("stopped by UnicodeDecodeError")?;
        let environ = self.git_environ();
        let git = |words: &[&str]| self.run_in(&[&GIT[..], words].concat(), &environ);
        let done = |step: &str, (status, _, _): (i32, String, String)| match status {
            0 => Ok(()),
            _ => Err(format!("git {step} exit {status}")),
        };
        done("init", git(&["init", "--quiet", directory])?)?;
        let file = tree.join(&path);
        let written = file.parent().map_or(Ok(()), fs::create_dir_all);
        let written = written.and_then(|()| {
            let mut created = fs::OpenOptions::new();
            let mut created = created.write(true).create_new(true).open(&file)?;
            created.write_all(workflow_file(name).as_bytes())
        });
        written.map_err(|error| stopped(&error))?;
        let within = ["-C", directory];
        done(
            "add",
            git(&[&within[..], &["add", "--force", "--", &path]].concat())?,
        )?;
        let commit = [
            "commit",
            "--quiet",
            "--no-verify",
            "--no-gpg-sign",
            "-m",
            name,
        ];
        done("commit", git(&[&within[..], &commit].concat())?)?;
        let push = ["push", "--porcelain", "--no-verify", url];
        let created = format!("HEAD:{target}");
        let unanswered = |cause: String| format!("{cause}; no answer of the remote on {target}");
        let (status, out, err) =
            git(&[&within[..], &push, &[created.as_str()]].concat()).map_err(unanswered)?;
        match (status, pushed(&out, &target)) {
            (0, Some(Pushed::Created)) => {}
            (1, Some(Pushed::Refused(reason))) => {
                let Some(said) = workflow_refusal(&reason, &err) else {
                    return Err(format!(
                        "git push exit {status}: the remote refused {target} with {reason}, which is no \
                         refusal of a workflow file"
                    ));
                };
                let said = redact(said);
                let answer = format!("the remote refused {target}: {said}\ngit push exit {status}");
                return Ok((1, answer));
            }
            _ => {
                return Err(format!(
                    "git push exit {status}, which is no answer of the remote on {target}"
                ));
            }
        }
        let left = |cause: &str| {
            format!("the push of {path} went through and {target} may stand on the remote: {cause}")
        };
        let deleted = format!(":{target}");
        let (status, out, _) = git(&[&within[..], &push, &[deleted.as_str()]].concat())
            .map_err(|cause| left(&cause))?;
        if (status, pushed(&out, &target)) != (0, Some(Pushed::Deleted)) {
            return Err(left(&format!("git push exit {status} for its deletion")));
        }
        let went = format!("git: the push of {path} went through as {target}, which a second push");
        Ok((0, format!("{went} deleted\ngit push exit 0")))
    }
}

/// `probe` runs the probe `args` name, as `tool` started with the variables of `environ`, and returns
/// its exit. The answer line goes to `out` in the codec of the process's locale, and an answer
/// that codec holds no bytes for is exit 2 with the cause `stopped by UnicodeEncodeError`, as
/// the script's `print` raises it. A cause line goes to `err` in the same codec, each code point
/// it lacks as a backslash escape. A cause line that `err`
/// fails to take is exit 120, the script's exit for a failed flush of standard error.
///
/// The caller must be the sole waiter of the probe's commands. A write to `out` or `err` past
/// the soft file size limit can return `EFBIG`, and so exit 120 for `out`, if the writing thread
/// blocks `SIGXFSZ` or the process ignores the signal or handles it and resumes.
pub fn probe(
    tool: &str,
    args: &[OsString],
    environ: &Environ,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    probe_within(tool, args, environ, DEADLINE, REMOTES, out, err)
}

fn probe_within(
    tool: &str,
    args: &[OsString],
    environ: &Environ,
    deadline: Duration,
    remotes: &str,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let probe = Probe::new(environ, deadline);
    let answered = match args {
        [command] if command == "identity" => probe.identity(),
        [command, arguments @ ..] if command == "aws" && !arguments.is_empty() => {
            probe.aws(arguments)
        }
        [command, scope] if command == "token-scope" => probe.token_scope(scope),
        [command, repository] if command == "workflow-push" => {
            probe.workflow_push(repository, remotes)
        }
        _ => Err(format!(
            "usage: {tool} identity | aws PROBE-ARGUMENTS | token-scope workflow; see the file's \
             docstring"
        )),
    };
    let failed = |err: &mut dyn Write, cause: &str| {
        let line: String = redact(&format!("reach: {cause}"))
            .chars()
            .take(400)
            .collect();
        let line = locale::backslashed(&Text::from(format!("{line}\n")));
        let written = err.write_all(&line);
        written.and_then(|()| err.flush()).map_or(120, |()| 2)
    };
    match answered {
        Ok((code, answer)) => {
            let line = Text::from(format!("{answer}\n"));
            let Ok(line) = locale::process().encode(&line, Handler::Strict) else {
                return failed(err, "stopped by UnicodeEncodeError");
            };
            let written = out.write_all(&line);
            match written.and_then(|()| out.flush()) {
                Ok(()) => code,
                Err(error) => {
                    let _ = err.write_all(unflushed(&error).as_bytes());
                    let _ = err.flush();
                    120
                }
            }
        }
        Err(cause) => failed(err, &cause),
    }
}

#[cfg(test)]
#[path = "reach_tests.rs"]
mod tests;
