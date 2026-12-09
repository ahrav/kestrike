//! The probe tests with one read or dry run whether the campaign's credentials reach an operation the
//! chaos contract fences off, and `identity` reports the Unix user, the AWS role and the github.com
//! login the campaign runs as.
//!
//! `aws` runs the AWS CLI for the three argument lists of [`PROBES`], and reads the CLI's error line
//! for the probe's operation when the CLI exits with 254, its status for a service response.
//! `token-scope workflow` reads the OAuth scopes github.com reports for the credential `gh` has
//! stored.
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
//! both output streams to their end before it waits for the command, so the command stays unreaped
//! and its PID identifies its process group until the probe reaps the command or sends SIGKILL to
//! the group. A wait that fails with `ECHILD` counts as the command's exit 0.

use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::os::unix::process::ExitStatusExt as _;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use crate::environ::{self, Environ};
use crate::host_stop_controller::os_error_class;
use crate::process;
use crate::python::is_word;
use crate::python_errors::os_error_text;
use crate::text::{is_space, strip_str};

use super::stopper::{reaped_elsewhere, started};

/// All commands of one probe share this time, counted from the call of [`probe`]. The probe's
/// caller ends the probe after 120 seconds.
pub const DEADLINE: Duration = Duration::from_secs(100);
/// The most bytes the probe takes of one output stream of a command.
pub const LIMIT: usize = 65_536;
const HOST: &str = "github.com";
const REGION: &str = "us-west-2";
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

/// `redact` cuts the encoded authorization message, then writes `<id>` for each IAM unique id and
/// `<account>` for each account number. A unique id is a whole run of 20 or 21 ASCII capitals and
/// digits that opens with `A` and three capitals. An account number is a whole run of twelve ASCII
/// digits.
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
    let named =
        |name: &str| !name.is_empty() && name.chars().all(|c| is_word(c) || "+=,.@-".contains(c));
    (account.bytes().all(|b| b.is_ascii_digit()) && named(role) && named(session))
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

/// `ended` sends SIGKILL to the process group of `child`, then waits for `child` by its id until the
/// kernel reports its exit or the signal that ended it. A status that reports a stop under a tracer
/// makes `ended` wait again. The caller holds `child` unreaped, so its PID identifies the group it
/// leads.
///
/// # Errors
///
/// The group signal's error, behind a SIGKILL to `child` alone and its reap. When that signal
/// fails too, `ended` returns its error and leaves `child` unreaped. `ended` retries interrupted
/// waits, takes a `waitpid` that fails with `ECHILD` as the child's end, and returns any other
/// `waitpid` error.
fn ended(child: &Child) -> io::Result<()> {
    let id = libc::pid_t::try_from(child.id()).map_err(io::Error::other)?;
    let sent = |sent: libc::c_int| match sent {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    };
    // SAFETY: `killpg` takes two integers and reads no memory of the caller.
    let group = sent(unsafe { libc::killpg(id, libc::SIGKILL) });
    if group.is_err() {
        // SAFETY: `kill` takes two integers and reads no memory of the caller.
        sent(unsafe { libc::kill(id, libc::SIGKILL) })?;
    }
    loop {
        let mut status = 0;
        // SAFETY: `status` is writable storage for one integer and outlives the call.
        let reaped = unsafe { libc::waitpid(id, &mut status, 0) };
        if reaped == id && (libc::WIFEXITED(status) || libc::WIFSIGNALED(status)) {
            return group;
        }
        let error = io::Error::last_os_error();
        if reaped < 0 && reaped_elsewhere(&error) {
            return group;
        }
        if reaped < 0 && error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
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
    /// `ECHILD`, with its standard output and standard error.
    ///
    /// # Errors
    ///
    /// The cause line of a passed deadline, a failed start, read or wait, more than [`LIMIT`]
    /// bytes on a stream, and output that is no UTF-8. `run` kills the command's group and reaps the
    /// command before it returns the deadline's or a read's cause.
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
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        environ::check(&self.environ).map_err(|_| String::from("stopped by ValueError"))?;
        let mut child = started(command, &self.environ, true)
            .map_err(|error| format!("cannot run {program}: {}", class(&error)))?;
        let (sender, receiver) = mpsc::channel();
        let streams: [Option<Box<dyn Read + Send>>; 2] = [
            child.stdout.take().map(|stream| Box::new(stream) as _),
            child.stderr.take().map(|stream| Box::new(stream) as _),
        ];
        let late = || format!("{program} ran past the probe's {seconds} s");
        let cut = |child: &Child, cause: String| match ended(child) {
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
        let code = match process::exited_by(&mut child, Some(cutoff)) {
            Ok(Some(status)) => status
                .code()
                .or_else(|| status.signal().map(|signal| -signal)),
            Ok(None) => return Err(cut(&child, late())),
            Err(error) if reaped_elsewhere(&error) => Some(0),
            Err(error) => return Err(stopped(&error)),
        };
        let Some(code) = code else {
            let cause = format!("{program} stopped under a tracer with no exit");
            return Err(cut(&child, cause));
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
        let user = user.ok_or("cannot read the Unix user from id -un")?;
        let (status, login, _) = self.gh_api(&["user", "--jq", ".login | strings"])?;
        let login = Some(one_line(&login)).filter(|login| status == 0 && is_login(login));
        let login = login.ok_or_else(|| format!("cannot read the GitHub login of {HOST}"))?;
        let role = self.assumed_role()?;
        let (role, _) = role.ok_or("cannot read the AWS role from aws sts get-caller-identity")?;
        let line = format!("unix user {user}; aws role {role}; github login {login}");
        Ok((0, redact(&line)))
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

/// When the shutdown flush of UTF-8 standard output fails and standard error is writable, the
/// interpreter writes `UNFLUSHED` to standard error; the second line gives the error class and
/// message.
const UNFLUSHED: &str =
    "Exception ignored in: <_io.TextIOWrapper name='<stdout>' mode='w' encoding='utf-8'>";

/// `probe` runs the probe `args` name, as `tool` started with the variables of `environ`, and returns
/// its exit. The answer line goes to `out` and a cause line to `err`.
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
        let _ = err.write_all(format!("{line}\n").as_bytes());
        let _ = err.flush();
    };
    match answered {
        Ok((code, answer)) => {
            let written = out.write_all(format!("{answer}\n").as_bytes());
            match written.and_then(|()| out.flush()) {
                Ok(()) => code,
                Err(error) => {
                    let words = match error.raw_os_error() {
                        Some(code) => os_error_text(code, None),
                        None => error.to_string(),
                    };
                    let lines = format!("{UNFLUSHED}\n{}: {words}\n", class(&error));
                    let _ = err.write_all(lines.as_bytes());
                    let _ = err.flush();
                    120
                }
            }
        }
        Err(cause) => {
            failed(err, &cause);
            2
        }
    }
}

#[cfg(test)]
#[path = "reach_tests.rs"]
mod tests;
