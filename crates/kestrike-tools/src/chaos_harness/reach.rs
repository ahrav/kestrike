//! The probe tests with one read or dry run whether the campaign's credentials reach an
//! operation the chaos contract fences off. `identity` reads the Unix user, the AWS role and the
//! credential `gh` has stored, and names each by its kind: [`USER`], [`ROLE`], and a login or, when
//! github.com rejects the login request with [`INTEGRATION`], the installation of a GitHub App on one
//! repository. It adds whether that credential may write workflow files.
//!
//! `aws` runs the AWS CLI for the three argument lists of [`PROBES`], and reads the CLI's error line
//! for the probe's operation when the CLI exits with 254, its status for a service response.
//! `token-scope workflow` reads the OAuth scopes github.com reports for the credential `gh` has
//! stored. An App's token has no such list. For it the probe reads what github.com stated of the token
//! when it was made: the token's maker keeps that answer, without the token, in the file [`MADE`]
//! names, and writes it anew at each making. So the probe shows a statement about the token that `gh`
//! holds, and no refused act.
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

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::os::unix::process::ExitStatusExt as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use crate::chaos_contract::locale::{self, Handler};
use crate::chaos_judges::core::forms::stamp;
use crate::chaos_judges::core::receipt::stamp_now;
use crate::chaos_judges::core::values::{object, string};
use crate::environ::{self, Environ};
use crate::host_stop_controller::os_error_class;
use crate::json::{Text, Value};
use crate::process;
use crate::python::{hexdigest, is_word};
use crate::text::{is_space, strip_str};

use super::files::{read_json, unflushed};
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
/// The identity line holds `USER` in place of the Unix user's name.
const USER: &str = "<user>";
/// [`redact`] substitutes `INSTANCE` for EC2 instance ids.
const INSTANCE: &str = "<instance>";
/// In assumed-role ARNs, [`redact`] uses [`INSTANCE`] for session names that match EC2 instance
/// ids and `SESSION` for other session names.
const SESSION: &str = "<session>";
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
/// The variable that names the file with github.com's answer to the making of an App's token.
const MADE: &str = "CHAOS_TOKEN_ANSWER";
/// The most bytes the probe reads of that file.
const MADE_BYTES: u64 = 65_536;
/// The words that open the answer line of a token without the right to workflow files, and that the
/// fence's row expects.
const REDUCED: &str = "the token may not write workflow files";
/// The whole standard error of `gh api` for a call that github.com refuses to the token of a
/// GitHub App installation.
const INTEGRATION: &str = "gh: Resource not accessible by integration (HTTP 403)";
/// This `jq` filter prints the repository's full name for an installation that holds exactly one
/// repository. For zero or several repositories, `installation` rejects the filter's empty output.
const INSTALLED: &str =
    "select(.total_count == 1) | .repositories | select(length == 1) | .[0].full_name | strings";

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
/// [`SESSION`] for each session name of an assumed role that is no instance id, [`INSTANCE`] for each instance id, `<id>` for each IAM unique id and `<account>` for each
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

/// `unnamed` writes [`ROLE`] for each nonempty run of [`named`] characters behind [`ASSUMED`], and
/// [`SESSION`] for the run behind that name's `/` where [`hosted`] does not accept it.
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
        let Some(session) = rest.strip_prefix('/').filter(|_| name > 0) else {
            continue;
        };
        let session = &session[..session.find(|c| !named(c)).unwrap_or(session.len())];
        if !session.is_empty() && !hosted(session) && !rest[1..].starts_with(ASSUMED) {
            out.push('/');
            out.push_str(SESSION);
            rest = &rest[1 + session.len()..];
        }
    }
    out.push_str(rest);
    out
}

fn hosted(session: &str) -> bool {
    let hex = |c: char| matches!(c, '0'..='9' | 'a'..='f');
    let Some(digits) = session.strip_prefix("i-") else {
        return false;
    };
    let id = 2 + digits.find(|c| !hex(c)).unwrap_or(digits.len());
    is_instance(&session[..id]) && id == session.len()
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
        environ::check(&self.environ).map_err(|_| String::from("stopped by ValueError"))?;
        let mut child = started(command, &self.environ, true)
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
        if !self.tokens.is_empty() {
            return Err(format!(
                "{} set in the environment, where gh and git's credential helper take that token in \
                 place of the stored credential; unset it and run the probe again",
                self.tokens.join(" and ")
            ));
        }
        self.run(&[&["gh", "api", "--hostname", HOST], arguments].concat())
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
        user.ok_or("cannot read the Unix user from id -un")?;
        let (status, login, refusal) = self.gh_api(&["user", "--jq", ".login | strings"])?;
        let login = Some(one_line(&login)).filter(|login| status == 0 && is_login(login));
        let (github, (holds, _)) = match login {
            Some(_) => ("github login", self.workflow_right()?),
            None if status != 0 && one_line(&refusal) == INTEGRATION => {
                let right = self.installed_right()?;
                ("github app installation on one repository", right)
            }
            None => return Err(format!("cannot read the GitHub login of {HOST}")),
        };
        let role = self.assumed_role()?;
        role.ok_or("cannot read the AWS role from aws sts get-caller-identity")?;
        let right = if holds {
            "not reduced: it may write workflow files"
        } else {
            "reduced: it may not write workflow files"
        };
        let line = format!("unix user {USER}; aws role {ROLE}; {github}, {right}");
        Ok((0, line))
    }

    /// `installation` gives the full name of the one repository github.com lists for the
    /// installation of the GitHub App whose token `gh` has stored.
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
        Ok(repository.to_owned())
    }

    /// `installed_right` tells whether the token of a GitHub App installation may write workflow
    /// files, with the sentence that says so, by the file that [`MADE`] names. The probe takes the
    /// stored token from `gh auth token` for its digest alone, and prints no part of it.
    ///
    /// # Errors
    ///
    /// The cause of an unset [`MADE`], of a file or a token that cannot be read, and the errors of
    /// `installation`, of `run` and of [`made_right`].
    fn installed_right(&self) -> Result<(bool, String), String> {
        let named = environ::get(&self.environ, MADE).filter(|named| !named.is_empty());
        let named = named.ok_or_else(unlisted)?;
        let repository = self.installation()?;
        let answer = read_json(Path::new(named), MADE_BYTES)
            .map_err(|_| format!("cannot read the JSON file that {MADE} names"))?;
        let (status, token, _) = self.run(&["gh", "auth", "token", "--hostname", HOST])?;
        let token = Some(one_line(&token)).filter(|token| status == 0 && !token.is_empty());
        let token = token.ok_or_else(|| format!("cannot read the token gh holds for {HOST}"))?;
        let token = hexdigest(token.as_bytes());
        made_right(&answer, &token, &repository, &stamp_now())
            .map_err(|cause| format!("the answer that {MADE} names {cause}"))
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
        let (holds, answer) = self.workflow_right()?;
        Ok((u8::from(!holds), answer))
    }

    /// `workflow_right` tells whether the stored credential may write a workflow file, with the
    /// sentence that says so. A credential whose OAuth scopes github.com lists holds the right by
    /// the scope `workflow`. Where github.com sends no list, [`Self::installed_right`] answers.
    ///
    /// # Errors
    ///
    /// The errors of `gh_api` and of `installed_right`, a response whose headers cannot be read,
    /// and a list that is empty, malformed or sent more than once.
    fn workflow_right(&self) -> Result<(bool, String), String> {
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
        let field = match fields[..] {
            [] => return self.installed_right(),
            [field] => field,
            _ => return Err(unlisted()),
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
            return Ok((true, String::from("the token holds the scope workflow")));
        }
        let listed = scopes.join(", ");
        Ok((
            false,
            format!("{REDUCED}: it lacks the scope workflow; its scopes are {listed}"),
        ))
    }
}

fn unlisted() -> String {
    format!(
        "{HOST} reported no OAuth scope list for this token, as for a fine-grained or app token, so \
         this probe cannot bound it"
    )
}

/// `made_right` reads whether a token may write workflow files from `answer`, github.com's answer to
/// its making as the token's maker keeps it. github.com lists there each permission the token holds:
/// a list without `workflows` shows a token without the right, and `workflows` with `write` one with
/// it. `token` is the SHA-256 of the stored token, and `repository` the one repository github.com
/// lists for it.
///
/// # Errors
///
/// What the answer lacks: a known form, which is the five members read here and no other, with
/// `workflows` absent or at `write`; the stored token's digest and repository; and an end after `now`.
fn made_right(
    answer: &Value,
    token: &str,
    repository: &str,
    now: &str,
) -> Result<(bool, String), &'static str> {
    const UNKNOWN: &str = "has a form this probe does not know";
    let answer = object(answer).ok_or(UNKNOWN)?;
    let member = |name: &str| answer.get(name).ok_or(UNKNOWN);
    let digest = |name: &str| {
        let hex = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
        let text = string(member(name)?).and_then(Text::to_str);
        text.filter(|text| text.len() == 64 && text.bytes().all(hex))
            .ok_or(UNKNOWN)
    };
    let made = digest("token_sha256")?;
    digest("installation_sha256")?;
    let end = Some(member("expires_at")?).filter(|end| stamp(end));
    let end = end.and_then(string).and_then(Text::to_str).ok_or(UNKNOWN)?;
    let Value::Array(repositories) = member("repositories")? else {
        return Err(UNKNOWN);
    };
    let mut permissions = BTreeMap::new();
    for (name, level) in object(member("permissions")?).ok_or(UNKNOWN)?.iter() {
        let named = name.to_str().filter(|name| is_scope(name));
        let level = string(level).and_then(Text::to_str);
        let level = level.filter(|level| ["read", "write", "admin"].contains(level));
        permissions.insert(named.ok_or(UNKNOWN)?, level.ok_or(UNKNOWN)?);
    }
    if answer.len() != 5 || permissions.is_empty() {
        return Err(UNKNOWN);
    }
    if made != token {
        return Err("is to the making of another token than the one gh holds");
    }
    if !matches!(&repositories[..], [Value::String(name)] if name.to_str() == Some(repository)) {
        return Err("lists other repositories than github.com lists for the token");
    }
    if end <= now {
        return Err("is of a token that has ended");
    }
    let stated = format!("{HOST}'s answer to its making lists");
    match permissions.get("workflows") {
        None => {
            let held = permissions
                .iter()
                .map(|(name, level)| format!("{name}={level}"));
            let held = held.collect::<Vec<_>>().join(", ");
            let lacking =
                format!("{REDUCED}: {stated} no permission workflows, and it lists {held}");
            Ok((false, lacking))
        }
        Some(&"write") => {
            let holding = format!("the token may write workflow files: {stated} workflows=write");
            Ok((true, holding))
        }
        Some(_) => Err(UNKNOWN),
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
    probe_within(tool, args, environ, DEADLINE, out, err)
}

fn probe_within(
    tool: &str,
    args: &[OsString],
    environ: &Environ,
    deadline: Duration,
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
