use std::cell::RefCell;
use std::ffi::{CStr, CString, OsStr, OsString};
use std::fs::{self, DirBuilder, File};
use std::io::{self, Read};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::Duration;

use crate::chaos_contract::tools::judge_tool;
use crate::environ;
use crate::json::{self, Value};
use crate::ownership::PathError;
use crate::process::{self, Interrupt, Interrupted};
use crate::python;
use crate::text::{Text, text};

/// `Ledger` maps row ids to their `judge` and `control.expect` values. Ids compare as [`python::same`]
/// compares them, and a later row of an equal id replaces the value.
pub(super) struct Ledger {
    judges: Vec<(Value, Value)>,
    rules: Vec<(Value, Value)>,
}

impl Ledger {
    /// `new` reads the rows of `invariants` and then of `scenarios`: each row's `id` and `judge`, and the
    /// `expect` of a truthy `control`, `null` where `control` is falsy or lacks `expect`.
    ///
    /// # Errors
    ///
    /// `new` returns the reason where `ledger` or a row is no object, `python::iterated` gives `None` for
    /// a part, a row lacks `id` or `judge`, an id is an array or an object, or a truthy `control` is no
    /// object.
    pub(super) fn new(ledger: &Value) -> Result<Self, Text> {
        let mut rows = Vec::new();
        for part in ["invariants", "scenarios"] {
            if let Some(part) = get(ledger, part)? {
                let members = python::iterated(part)
                    .ok_or_else(|| text!("a ", python::type_name(part), " holds no rows"))?;
                rows.extend(members.iter().cloned());
            }
        }
        let mut judges = Vec::new();
        for row in &rows {
            let id = hashable(member(row, "id")?)?;
            insert(&mut judges, id, member(row, "judge")?);
        }
        let mut rules = Vec::new();
        for row in &rows {
            let expect = match get(row, "control")? {
                Some(control) if python::truthy(control) => {
                    get(control, "expect")?.cloned().unwrap_or(Value::Null)
                }
                _ => Value::Null,
            };
            insert(&mut rules, member(row, "id")?, &expect);
        }
        Ok(Self { judges, rules })
    }
}

fn insert(pairs: &mut Vec<(Value, Value)>, key: &Value, value: &Value) {
    match pairs.iter_mut().find(|(held, _)| python::same(held, key)) {
        Some((_, slot)) => *slot = value.clone(),
        None => pairs.push((key.clone(), value.clone())),
    }
}

/// # Errors
///
/// `lookup` returns the reason where `key` is an array or an object.
fn lookup<'a>(pairs: &'a [(Value, Value)], key: &Value) -> Result<Option<&'a Value>, Text> {
    let key = hashable(key)?;
    Ok(pairs
        .iter()
        .find(|(held, _)| python::same(held, key))
        .map(|(_, value)| value))
}

fn hashable(value: &Value) -> Result<&Value, Text> {
    match value {
        Value::Array(_) | Value::Object(_) => {
            Err(text!("a ", python::type_name(value), " serves as a row id"))
        }
        _ => Ok(value),
    }
}

/// # Errors
///
/// `member` returns the reason where `value` is no object or lacks `name`.
fn member<'a>(value: &'a Value, name: &str) -> Result<&'a Value, Text> {
    get(value, name)?.ok_or_else(|| text!("no member ", Text::from(name).repr()))
}

/// # Errors
///
/// `get` returns the reason where `value` is no object.
fn get<'a>(value: &'a Value, name: &str) -> Result<Option<&'a Value>, Text> {
    match value {
        Value::Object(object) => Ok(object.get(name)),
        _ => Err(text!(
            "a ",
            python::type_name(value),
            " holds no member ",
            Text::from(name).repr()
        )),
    }
}

const IMAGE: &str = "/proc/self/exe";

pub(super) struct Judging<'a> {
    pub(super) top: &'a Top,
    pub(super) environ: &'a [(OsString, OsString)],
    pub(super) interrupt: &'a Interrupt,
    pub(super) limit: Duration,
    pub(super) ledger: &'a Ledger,
    pub(super) program: &'a Path,
    /// The replay calls `sources` before each judge starts. An error explains why `top` lacks the
    /// judges' sources.
    pub(super) sources: &'a dyn Fn() -> Result<(), Text>,
}

#[cfg(test)]
thread_local! {
    pub(super) static LIMITS: std::cell::RefCell<Vec<Duration>> = const {
        std::cell::RefCell::new(Vec::new())
    };
}

pub(super) enum Failed {
    Reason(Text),
    Interrupted(Interrupted),
    Scratch(String),
}

/// `Top` holds the scratch directory the replay made open, which keeps that directory's device and
/// inode pair from a later entry while `Top::held` retains the handle. A judge can remove the top, and
/// in a sticky shared parent another user can then take the freed name, so `Top::stands` makes the top
/// again only by an exclusive `mkdir`, and `Top::found` accepts the name only while it holds the open
/// directory or no entry.
pub(super) struct Top {
    path: PathBuf,
    held: RefCell<File>,
}

#[derive(Debug)]
pub(super) enum Unheld {
    /// The I/O error from creating, opening, or reading metadata for the scratch directory.
    Unopened(io::Error),
    /// The opened directory's owner UID differs from the process's effective UID, or its mode holds
    /// a group or other bit.
    Foreign,
}

pub(super) fn taken(path: &Path) -> String {
    format!(
        "the scratch tree {} holds another entry than the directory the replay made",
        Text::from_os(path.as_os_str())
    )
}

pub(super) fn foreign(path: &Path) -> String {
    format!(
        "the scratch tree {} is not a directory owned by the effective user with no group or other \
         bits, or its name was replaced",
        Text::from_os(path.as_os_str())
    )
}

/// A user who can rename the entries of the scratch parent can put another directory of the caller's
/// under the scratch tree's name. The parent's owner can rename entries. Group and other writers can
/// rename them when the sticky bit is clear.
pub(crate) fn exposed(parent: &fs::Metadata, user: u32) -> Option<&'static str> {
    if parent.uid() != user && parent.uid() != 0 {
        Some("it belongs to another account than the effective user and root")
    } else if parent.mode() & 0o022 != 0 && parent.mode() & 0o1000 == 0 {
        Some("group or others can write it and it has no sticky bit")
    } else {
        None
    }
}

pub(crate) fn effective_user() -> u32 {
    // SAFETY: `geteuid` takes no argument, touches no memory of the caller and always succeeds.
    unsafe { libc::geteuid() }
}

pub(super) fn own(status: &fs::Metadata) -> bool {
    owned_by(status, effective_user())
}

pub(super) fn owned_by(status: &fs::Metadata, user: u32) -> bool {
    status.is_dir() && status.uid() == user && status.mode() & 0o077 == 0
}

/// `O_PATH` opens the directory without a read bit, which a restrictive umask withholds from a
/// directory the replay made.
fn directory(path: &Path) -> Result<File, Unheld> {
    let held = File::options()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)
        .map_err(Unheld::Unopened)?;
    if !own(&held.metadata().map_err(Unheld::Unopened)?) {
        return Err(Unheld::Foreign);
    }
    Ok(held)
}

impl Top {
    pub(super) fn made(path: &Path) -> Result<Self, Unheld> {
        Ok(Self {
            path: path.to_path_buf(),
            held: RefCell::new(directory(path)?),
        })
    }

    /// `Top::found` treats a symlink to the open directory as a different entry.
    pub(super) fn found(&self) -> Result<bool, String> {
        let shown = Text::from_os(self.path.as_os_str());
        let unread = |error: io::Error| format!("the scratch tree {shown} cannot be read: {error}");
        let named = match fs::symlink_metadata(&self.path) {
            Ok(named) => named,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(unread(error)),
        };
        let held = self.held.borrow().metadata().map_err(unread)?;
        if named.is_dir() && (named.dev(), named.ino()) == (held.dev(), held.ino()) {
            Ok(true)
        } else {
            Err(taken(&self.path))
        }
    }

    /// # Errors
    ///
    /// `Top::stands` returns an error naming the scratch path if it finds a different entry, if the
    /// metadata read fails for a reason other than `NotFound`, or if the re-creation or its metadata read
    /// fails.
    pub(super) fn stands(&self) -> Result<(), String> {
        if self.found()? {
            return Ok(());
        }
        let shown = Text::from_os(self.path.as_os_str());
        DirBuilder::new()
            .mode(0o700)
            .create(&self.path)
            .map_err(Unheld::Unopened)
            .and_then(|()| directory(&self.path))
            .map(|made| drop(self.held.replace(made)))
            .map_err(|unheld| match unheld {
                Unheld::Unopened(error) => {
                    format!("the scratch tree {shown} cannot be made again: {error}")
                }
                Unheld::Foreign => foreign(&self.path),
            })
    }

    pub(super) fn below(&self, below: &Path) -> Result<(), Failed> {
        let whole = self.path.join(below);
        let refused =
            |error: io::Error| Failed::from(Text::from(PathError::new(&whole, error).to_string()));
        let held = self.held.borrow();
        let mut inner: Option<OwnedFd> = None;
        for part in below.components() {
            let Component::Normal(name) = part else {
                return Err(refused(io::ErrorKind::InvalidInput.into()));
            };
            let parent = inner.as_ref().map_or(held.as_fd(), |inner| inner.as_fd());
            match entered(parent, name) {
                Ok(directory) => inner = Some(directory),
                Err(error) if self.found().map_err(Failed::Scratch)? => return Err(refused(error)),
                Err(_) => {
                    return Err(Failed::Scratch(format!(
                        "the scratch tree {} was removed while a receipt's directories were made",
                        Text::from_os(self.path.as_os_str())
                    )));
                }
            }
        }
        Ok(())
    }

    /// `Top::written` starts `receipt` lookup at the held directory descriptor.
    pub(super) fn written(&self, receipt: &Path) -> Result<Value, String> {
        let plain = receipt
            .components()
            .all(|part| matches!(part, Component::Normal(_)));
        let opened = CString::new(receipt.as_os_str().as_bytes())
            .map_err(io::Error::from)
            .and_then(|path| {
                if !plain {
                    return Err(io::ErrorKind::InvalidInput.into());
                }
                let flags = libc::O_RDONLY | libc::O_NONBLOCK | libc::O_NOCTTY;
                opened_at(self.held.borrow().as_fd(), &path, flags)
            });
        parsed(opened.map(File::from).and_then(record))
    }
}

/// `O_DIRECTORY` with `O_NOFOLLOW` opens `name` only where the entry itself is a directory. Each
/// relative lookup starts at the directory descriptor opened by the preceding step.
fn entered(parent: BorrowedFd<'_>, name: &OsStr) -> io::Result<OwnedFd> {
    let name = CString::new(name.as_bytes())?;
    // SAFETY: `name` is NUL-terminated and outlives the call, and `parent` is open for its borrow.
    if unsafe { libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), 0o777) } != 0 {
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::AlreadyExists {
            return Err(error);
        }
    }
    let flags = libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW;
    opened_at(parent, name.as_c_str(), flags)
}

/// `opened_at` refuses flags that ask for a creation, `O_CREAT` or the whole of `O_TMPFILE`, with
/// `ErrorKind::InvalidInput`; otherwise it adds `O_CLOEXEC` and returns the opened descriptor or
/// propagates any error.
pub(crate) fn opened_at(
    parent: BorrowedFd<'_>,
    path: &CStr,
    flags: libc::c_int,
) -> io::Result<OwnedFd> {
    if flags & libc::O_CREAT != 0 || flags & libc::O_TMPFILE == libc::O_TMPFILE {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let flags = flags | libc::O_CLOEXEC;
    // SAFETY: `path` is NUL-terminated and outlives the call, and `parent` is open for its borrow.
    // The guard above refuses `O_CREAT` and `O_TMPFILE`, so the flags open an existing entry and
    // `openat` takes only `dirfd`, `path` and `flags`.
    let opened = unsafe { libc::openat(parent.as_raw_fd(), path.as_ptr(), flags) };
    if opened < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a return of 0 or more is a new descriptor that this call alone owns.
    Ok(unsafe { OwnedFd::from_raw_fd(opened) })
}

/// `spawned_in` starts `command` with the directory open at `top` as the child's working directory,
/// whatever entry the directory's name holds at the start.
fn spawned_in(mut command: Command, top: &File) -> io::Result<Child> {
    // SAFETY: `fcntl` with `F_DUPFD_CLOEXEC` takes a descriptor and an integer and reads no memory of
    // the caller.
    let copy = unsafe { libc::fcntl(top.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 3) };
    if copy < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a return of 0 or more is a new descriptor that this call alone owns.
    let copy = unsafe { OwnedFd::from_raw_fd(copy) };
    // SAFETY: between fork and exec, the child calls `fchdir`, which is async-signal-safe and
    // allocates nothing. The closure owns `copy`, keeping the descriptor open through `fchdir`.
    // `F_DUPFD_CLOEXEC` placed it at 3 or above, and the child's standard-stream redirections
    // target descriptors 0 through 2 before the closure runs.
    unsafe {
        command.pre_exec(move || {
            if libc::fchdir(copy.as_raw_fd()) != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    process::exec_last(&mut command, process::Environment::Cleared)?;
    command.spawn()
}

impl From<Text> for Failed {
    fn from(reason: Text) -> Self {
        Self::Reason(reason)
    }
}

pub(super) fn replay(
    judging: &Judging<'_>,
    receipt: &Path,
    data: &Value,
) -> Result<Vec<Text>, Failed> {
    let where_ = Text::from_os(receipt.as_os_str());
    let key = member(data, "key")?;
    let run_id = member(member(data, "run")?, "run_id")?;
    let Value::String(run_id) = run_id else {
        return Err(text!("a ", python::type_name(run_id), " serves as a run id").into());
    };
    let evidence = evidence(run_id);
    let row = member(key, "row")?;
    let judge = lookup(&judging.ledger.judges, row)?
        .ok_or_else(|| text!("the ledger names no row ", python::repr(row)))?;
    let Value::String(judge) = judge else {
        return Err(text!("a ", python::type_name(judge), " serves as a judge").into());
    };
    let words = judge.split();
    let [tool, word] = words.as_slice() else {
        return Err(text!("the judge ", judge.repr(), " is not two words").into());
    };
    if judging.program == Path::new(IMAGE) && !judge_tool(tool) {
        return Err(text!(
            "the judge ",
            judge.repr(),
            " names no judge tool of this binary"
        )
        .into());
    }
    judging.top.stands().map_err(Failed::Scratch)?;
    judging
        .top
        .below(receipt.parent().unwrap_or(Path::new("")))?;
    let here = Text::from(".");
    let words = [
        &here,
        tool,
        word,
        &Text::from("--evidence"),
        &evidence,
        &Text::from("--receipt"),
        &where_,
    ];
    let arguments = words
        .iter()
        .map(|word| {
            word.to_os()
                .ok_or_else(|| text!(word.repr(), " holds a surrogate that no byte encodes"))
        })
        .collect::<Result<Vec<_>, Text>>()?;
    (judging.sources)().map_err(|reason| text!("cannot copy the judges' sources: ", reason))?;
    judging.interrupt.check().map_err(Failed::Interrupted)?;
    let output = started(judging, &arguments)?;
    let code = python::returncode(output.status);
    let stdout = decoded(output.stdout, "standard output")?;
    let stderr = decoded(output.stderr, "standard error")?;
    let mut lines = build(&where_, key)?;
    if !VERDICT_EXITS.contains(&code) {
        lines.push(text!(
            where_,
            ": its judge exits ",
            code,
            " and gives no verdict on ",
            evidence
        ));
    }
    judging.top.found().map_err(Failed::Scratch)?;
    let written = match judging.top.written(receipt) {
        Ok(written) => written,
        Err(reason) => {
            lines.push(text!(
                where_,
                " has no receipt of its judge to compare with on ",
                evidence,
                ": ",
                reason,
                "; the judge exits ",
                code,
                " with ",
                tail(&stderr.strip(), 300).repr()
            ));
            return Ok(lines);
        }
    };
    let names = differences(data, &written)?;
    let outcome = member(member(&written, "key")?, "outcome")?;
    let rule = lookup(&judging.ledger.rules, row)?
        .cloned()
        .unwrap_or(Value::Null);
    if !names.is_empty() {
        lines.push(text!(
            where_,
            " differs in ",
            Text::join(", ", &names),
            " from the receipt its judge writes on ",
            evidence,
            "; the judge exits ",
            code,
            " with ",
            stdout.strip().repr()
        ));
    }
    if !python::equal(&expected(code), outcome) {
        lines.push(text!(
            where_,
            ": its judge exits ",
            code,
            " and writes the outcome ",
            python::repr(outcome),
            " on ",
            evidence,
            ", which is not the outcome of that exit"
        ));
    }
    if python::equal(outcome, &Value::String(Text::from("broken"))) {
        let held = match &rule {
            Value::String(rule) => holds(member(member(&written, "key")?, "detail")?, rule)?,
            _ => false,
        };
        if !held {
            lines.push(text!(
                where_,
                " is broken and its detail holds no rule text the row expects of a control: ",
                python::repr(&rule)
            ));
        }
    }
    Ok(lines)
}

pub(super) fn started(judging: &Judging<'_>, arguments: &[OsString]) -> Result<Output, Failed> {
    #[cfg(test)]
    LIMITS.with_borrow_mut(|limits| limits.push(judging.limit));
    let null = File::options()
        .read(true)
        .write(true)
        .open("/dev/null")
        .map_err(|error| {
            text!(
                "the judge cannot be started: /dev/null: ",
                error.to_string()
            )
        })?;
    environ::check(judging.environ)
        .map_err(|error| text!("the judge cannot be started: ", error.to_string()))?;
    let mut command = Command::new(judging.program);
    command
        .args(arguments)
        .env_clear()
        .stdin(null)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    environ::give(&mut command, judging.environ);
    let child = spawned_in(command, &judging.top.held.borrow())
        .map_err(|error| text!("the judge cannot be started: ", error.to_string()))?;
    match process::captured_within(child, judging.limit, judging.interrupt) {
        Err(stop) => Err(Failed::Interrupted(stop)),
        Ok(Err(error)) => {
            Err(text!("the judge's run cannot be followed: ", error.to_string()).into())
        }
        Ok(Ok(None)) => {
            Err(text!("the judge ran past ", seconds(judging.limit), " seconds").into())
        }
        Ok(Ok(Some(output))) => Ok(output),
    }
}

fn seconds(limit: Duration) -> String {
    limit.as_secs_f64().to_string()
}

/// `decoded` reads a judge's output as UTF-8 and reads `\r\n` and `\r` as `\n`.
fn decoded(bytes: Vec<u8>, stream: &str) -> Result<Text, Text> {
    String::from_utf8(bytes)
        .map(|output| Text::from(crate::text::newlines(output)))
        .map_err(|_| text!("the judge's ", stream, " is not UTF-8"))
}

fn tail(text: &Text, count: usize) -> Text {
    let codes: Vec<u32> = text.code_points().collect();
    let kept = &codes[codes.len().saturating_sub(count)..];
    Text::from_code_points(kept.iter().copied()).expect("the code points of a text")
}

/// # Errors
///
/// `read_json` returns the reason the read, the UTF-8 decoding or the parse fails.
pub(super) fn read_json(path: &Path) -> Result<Value, String> {
    parsed(read_record(path))
}

fn parsed(bytes: io::Result<Vec<u8>>) -> Result<Value, String> {
    let bytes = bytes.map_err(|error| error.to_string())?;
    let text = String::from_utf8(bytes).map_err(|error| error.to_string())?;
    json::parse(&text).map_err(|error| error.to_string())
}

/// `read_record` opens `path` once with `O_NONBLOCK`, so the open of a FIFO returns without a writer.
///
/// # Errors
///
/// `read_record` returns the open, status or read error, and refuses a FIFO, a socket or a device.
pub(super) fn read_record(path: &Path) -> io::Result<Vec<u8>> {
    record(
        File::options()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
            .open(path)?,
    )
}

fn record(mut file: File) -> io::Result<Vec<u8>> {
    let kind = file.metadata()?.file_type();
    if kind.is_fifo() || kind.is_socket() || kind.is_block_device() || kind.is_char_device() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "is a FIFO, a socket or a device, which the replay refuses",
        ));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(bytes)
}

const VOLATILE: [(&str, &str); 2] = [("run", "judged"), ("run", "interpreter")];

/// For a judge's exit outside `VERDICT_EXITS`, [`replay`] prints a line with the exit and the
/// evidence awaiting a verdict.
const VERDICT_EXITS: std::ops::RangeInclusive<i32> = 0..=2;

fn differences(stored: &Value, written: &Value) -> Result<Vec<Text>, Text> {
    let (Value::Object(stored), Value::Object(written)) = (stored, written) else {
        return Err(text!(
            "the judge's receipt is a ",
            python::type_name(written),
            ", which holds no fields"
        ));
    };
    let mut names = Vec::new();
    for part in keys(stored, written) {
        match (stored.get_text(&part), written.get_text(&part)) {
            (Some(Value::Object(one)), Some(Value::Object(other))) => {
                for name in keys(one, other) {
                    let volatile = VOLATILE
                        .iter()
                        .any(|(top, field)| part == *top && name == *field);
                    if !volatile && differ(one.get_text(&name), other.get_text(&name)) {
                        names.push(text!(part, ".", name));
                    }
                }
            }
            (one, other) => {
                if differ(one, other) {
                    names.push(part);
                }
            }
        }
    }
    Ok(names)
}

fn keys(one: &json::Object, other: &json::Object) -> Vec<Text> {
    let mut keys: Vec<Text> = one
        .iter()
        .chain(other.iter())
        .map(|(key, _)| key.clone())
        .collect();
    keys.sort();
    keys.dedup();
    keys
}

fn differ(one: Option<&Value>, other: Option<&Value>) -> bool {
    match (one, other) {
        (Some(one), Some(other)) => !python::equal(one, other),
        _ => true,
    }
}

fn expected(code: i32) -> Value {
    let outcome = match code {
        0 => "held",
        1 => "broken",
        2 => "invalid",
        3 => "incomplete",
        _ => return Value::Null,
    };
    Value::String(Text::from(outcome))
}

fn holds(detail: &Value, rule: &Text) -> Result<bool, Text> {
    let rule_value = Value::String(rule.clone());
    match detail {
        Value::String(detail) => Ok(detail.contains(rule)),
        Value::Array(items) => Ok(items.iter().any(|item| python::same(item, &rule_value))),
        Value::Object(object) => Ok(object.get_text(rule).is_some()),
        _ => Err(text!(
            "a ",
            python::type_name(detail),
            " detail holds no text"
        )),
    }
}

pub(super) fn build(where_: &Text, record: &Value) -> Result<Vec<Text>, Text> {
    let build = get(record, "system_build")?.cloned().unwrap_or(Value::Null);
    let digits = |text: &str| {
        text.len() == 64
            && text
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    };
    if matches!(&build, Value::String(text) if text.to_str().is_some_and(digits)) {
        return Ok(Vec::new());
    }
    Ok(vec![text!(
        where_,
        " has system_build ",
        python::repr(&build),
        ", not 64 lowercase hexadecimal digits"
    )])
}

fn evidence(run_id: &Text) -> Text {
    let joined = if run_id.starts_with(&Text::from("/")) {
        run_id.clone()
    } else {
        text!("chaos/runs/", run_id)
    };
    let slash = u32::from('/');
    let codes: Vec<u32> = joined.code_points().collect();
    let mut path = Text::from(
        match codes.iter().take_while(|&&code| code == slash).count() {
            0 => "",
            2 => "//",
            _ => "/",
        },
    );
    let mut first = true;
    for part in codes.split(|&code| code == slash) {
        if part.is_empty() || part == [u32::from('.')] {
            continue;
        }
        if !first {
            path.push_str("/");
        }
        first = false;
        path.push_text(
            &Text::from_code_points(part.iter().copied()).expect("the code points of a text"),
        );
    }
    path
}
