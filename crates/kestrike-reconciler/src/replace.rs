//! The word `replace`: one recorded attempt that replaces the unit's executable, its configuration and its unit file
//! together, between two builds that read different formats of the configuration, and the way back.
//!
//! ONE-LOCK: [`replace`] takes the lock of the unit's hold file ahead of its first read and keeps it to its end, so
//! a second attempt ends at [`cli::EXIT_LOCKED`] and meets no act of the first.
//!
//! RECORD-FIRST: a line of the record is written and synced ahead of each act and behind it ([`Acting::append`]).
//! Where a write fails the order ends there, ahead of the act.
//!
//! READ-THEN-ACT: each act stands directly behind one read of the host and the row that `attempt::row` gives for it.
//! The preparation makes files of its own names alone, and a refusal there leaves every file that a unit reads.
//!
//! CHECKED-COPY: the executable that is started, for its `verdict` and by the unit, is the attempt's own copy, held
//! to the digest that the command line names ahead of its first run.
//!
//! NO-VALUE: a line of this module shows the configuration's `format` as 1, 2 or `unknown` and the names of its
//! fields. What the `verdict` prints goes into two private files of the attempt.

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fmt::Display;
use std::fs::{self, DirBuilder, File, OpenOptions, Permissions, TryLockError};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt, fchown};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use kestrike::failover::report::executable_sha256;
use kestrike_aws::sha256_hex;
use serde_json::{Map, Value};

use crate::attempt::{
    Act, BUILD, CONFIG, FORM, Head, Known, Mark, Record, Row, Ruling, Run, Side, Stands, UNIT, row,
    term,
};
use crate::config::{FORMAT, LIMIT};
use crate::file::{self, Access};
use crate::running_file::{MANAGER, NAME, asking, invocation, replied, value};
use crate::{cli, run};

/// The format of the configuration that the build ahead of this one reads.
const FORMER: u32 = 1;
/// The host's user database, by its absolute path.
const USERS: &str = "/usr/bin/getent";
/// The first line of a hold file.
const HOLDS: &[u8] = b"holds kestrike-reconciler v1\n";
/// What one read asks the service manager of the unit.
const ASKED: &str =
    "ActiveState,Job,InvocationID,ExecStart,FragmentPath,UnitFileState,LimitCORE,LimitCORESoft";
const SHOW: [&str; 4] = ["show", "-p", ASKED, NAME];

/// What the command line gives an attempt that begins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Begin {
    pub build: PathBuf,
    pub sha256: String,
    pub unit: PathBuf,
    pub outgoing: String,
    /// On the way back alone, the former build's configuration.
    pub former: Option<PathBuf>,
    /// The fields in which the configuration that goes back differs from `former`.
    pub differs: BTreeSet<String>,
    /// Whether the call ends behind the `verdict`, which a person judges ahead of an order of its own.
    pub tries: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order {
    pub attempt: PathBuf,
    pub lock: PathBuf,
    pub ruled_out: Option<Ruling>,
    /// The digest of the hold file in which a person found no hold that stands.
    pub no_hold: Option<String>,
    /// None for an attempt that goes on from its record.
    pub begin: Option<Begin>,
}

/// How a call ended: its exit status and the text that says so.
#[derive(Debug, PartialEq, Eq)]
pub struct End {
    pub code: u8,
    pub text: String,
}

fn end(code: u8, text: impl Display) -> End {
    let text = format!("kestrike-reconciler: {text}\n");
    End { code, text }
}

fn refusal(code: u8, cause: impl Display) -> End {
    let text = format!("refused: {cause}; no file that a unit reads was changed");
    end(code, text)
}

/// A cause that ends the preparation, which made no act.
impl From<String> for End {
    fn from(cause: String) -> Self {
        refusal(cli::EXIT_CONFIG, cause)
    }
}

fn nothing(cause: impl Display) -> End {
    let owner = "start and install nothing further, and take this line to the escalation owner of step 3 of \
                 RB-control-plane";
    let text = format!("no act is allowed: {cause}; {owner}");
    end(cli::EXIT_NOTHING, text)
}

/// The host as an order acts on it. A case takes the service manager's place and ends an order at any point.
pub trait Acting {
    /// The service manager's reply to `words`.
    fn manager(&mut self, words: &[&str]) -> Result<String, String>;

    /// The user and the group of the service.
    fn service(&self) -> (u32, u32);

    /// The exit status of `build`'s `verdict` on `config`, as the service's user, its two outputs in `outputs`.
    fn verdict(&mut self, build: &Path, config: &Path, outputs: [File; 2]) -> Result<i32, String>;

    /// Writes `text` behind the record's last line and syncs it (RECORD-FIRST).
    fn append(&mut self, record: &mut File, text: &str) -> io::Result<()> {
        record.write_all(text.as_bytes())?;
        record.sync_all()
    }

    /// Shows a person `line` while the order is at work.
    fn tell(&mut self, line: &str) {
        cli::report(format_args!("{line}"));
    }

    fn act(&mut self, act: Act, attempt: &Path, head: &Head) -> Result<(), String>
    where
        Self: Sized,
    {
        made(self, act, attempt, head)
    }

    /// Whether the wall clock stands two whole seconds above `changed`, behind a wait of three seconds at the most.
    fn settled(&mut self, changed: i64) -> bool {
        (0..4).any(|wait| {
            std::thread::sleep(Duration::from_secs(u64::from(wait > 0)));
            let now = i64::try_from(run::wall_us() / 1_000_000);
            now.is_ok_and(|now| now >= changed.saturating_add(2))
        })
    }
}

/// The host itself: the service manager's program and the service's user and group.
pub struct Real {
    pub manager: String,
    pub service: (u32, u32),
}

impl Real {
    fn find() -> Result<Self, String> {
        let reply = replied(USERS, asking(USERS, &["passwd", NAME]).output())?;
        let id = |at| reply.split(':').nth(at).and_then(|id| id.parse().ok());
        let (Some(user @ 1..), Some(group)) = (id(2), id(3)) else {
            return Err(format!("{USERS} names no user {NAME} other than root"));
        };
        let (manager, service) = (MANAGER.to_owned(), (user, group));
        Ok(Self { manager, service })
    }
}

impl Acting for Real {
    fn manager(&mut self, words: &[&str]) -> Result<String, String> {
        replied(&self.manager, asking(&self.manager, words).output())
    }

    fn service(&self) -> (u32, u32) {
        self.service
    }

    fn verdict(&mut self, build: &Path, config: &Path, outputs: [File; 2]) -> Result<i32, String> {
        let [out, err] = outputs;
        let mut command = Command::new(build);
        command.args(["verdict", "--config"]).arg(config);
        command.env_clear().current_dir("/").stdin(Stdio::null());
        command.uid(self.service.0).gid(self.service.1);
        let ended = at(build, command.stdout(out).stderr(err).status())?;
        at(build, ended.code().ok_or(ended))
    }
}

/// The result of an act on `path`, whose error names it.
fn at<T>(path: &Path, result: Result<T, impl Display>) -> Result<T, String> {
    result.map_err(|error| format!("{}: {error}", path.display()))
}

fn holds(path: &Path, holds: bool, cause: &str) -> Result<(), String> {
    at(path, holds.then_some(()).ok_or(cause))
}

fn digest(path: &Path) -> Result<String, String> {
    let digest = at(path, executable_sha256(path))?;
    Ok(digest.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// The digest and the mode of the regular file at `path`, a link there unfollowed, which root or this process's
/// user owns and nobody else may write.
fn known(path: &Path) -> Result<Known, String> {
    let pin = at(path, file::named(path))?;
    at(path, file::checked(&pin, Access::Readable))?;
    let sha256 = digest(format!("/proc/thread-self/fd/{}", pin.as_raw_fd()).as_ref())?;
    let mode = at(path, pin.metadata())?.mode() & 0o7777;
    Ok(Known { sha256, mode })
}

/// The bytes at `path` with what [`known`] says of the same bytes.
fn read(path: &Path) -> Result<(Vec<u8>, Known), String> {
    let known = known(path)?;
    let bytes = at(path, file::read(path, LIMIT, Access::Readable))?;
    let same = sha256_hex(&bytes) == known.sha256;
    holds(path, same, "the file changed under its read")?;
    Ok((bytes, known))
}

/// The `format` that `config` states, as the one word that a line shows of it (NO-VALUE).
fn format(config: &[u8]) -> &'static str {
    match file::format(config) {
        Ok(FORMER) => "1",
        Ok(FORMAT) => "2",
        _ => "unknown",
    }
}

/// A new file of this process's user with mode 0600 at `path`, where nothing may stand, with `bytes` in it, synced.
fn written(path: &Path, bytes: &[u8]) -> Result<File, String> {
    let mut options = OpenOptions::new();
    let options = options.write(true).create_new(true).mode(0o600);
    let mut file = at(path, options.open(path))?;
    at(path, file.write_all(bytes).and_then(|()| file.sync_all()))?;
    Ok(file)
}

/// Copies `from` into a new file at `to`, syncs it and returns the copy's SHA-256. The copy takes `mode` once its
/// bytes are written, and stays private with none.
fn copied(from: &Path, to: &Path, mode: Option<u32>) -> Result<String, String> {
    let (mut source, mut copy) = (at(from, file::regular(from))?, written(to, b"")?);
    at(to, io::copy(&mut source, &mut copy))?;
    if let Some(mode) = mode {
        at(to, copy.set_permissions(Permissions::from_mode(mode)))?;
    }
    at(to, copy.sync_all())?;
    digest(to)
}

fn synced(path: &Path) -> Result<(), String> {
    at(path, File::open(path).and_then(|file| file.sync_all()))
}

fn parent(path: &Path) -> &Path {
    path.parent().unwrap_or(Path::new("/"))
}

/// The attempt's own name beside `path`: the path with the name of the attempt's directory behind it.
fn beside(path: &Path, attempt: &Path) -> PathBuf {
    let mut name = OsString::from(path);
    name.push(".");
    name.push(attempt.file_name().unwrap_or_default());
    name.into()
}

fn renamed(from: &Path, to: &Path) -> Result<(), String> {
    at(from, fs::rename(from, to))?;
    synced(parent(to))
}

/// Makes `act` of the attempt in the directory `attempt`. Each act can be made again over its own half-made work.
fn made(acting: &mut impl Acting, act: Act, attempt: &Path, head: &Head) -> Result<(), String> {
    let place = |file: usize, name: &str| {
        let (to, known) = (&head.paths[file], &head.incoming[file]);
        let stage = beside(to, attempt);
        match fs::remove_file(&stage) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => at(&stage, Err(error))?,
            _ => {}
        }
        let copy = copied(&attempt.join(name), &stage, Some(known.mode))?;
        let same = copy == known.sha256;
        holds(
            &stage,
            same,
            "the copy is not the file of the attempt's head",
        )?;
        renamed(&stage, to)
    };
    let words: &[&str] = match act {
        Act::Rename => return renamed(&head.candidate, &head.paths[CONFIG]),
        Act::Install => return place(BUILD, "build"),
        Act::Unit => return place(UNIT, "unit"),
        Act::Stop => &["stop", NAME],
        Act::Reload => &["daemon-reload"],
        Act::Start | Act::Restart => &["start", NAME],
    };
    acting.manager(words).map(drop)
}

/// The command of the unit over the executable and the configuration of `paths`, as its unit file states it.
fn command([build, config, _]: &[PathBuf; 3]) -> String {
    format!("{} run --config {}", build.display(), config.display())
}

/// Whether `reply` holds the [`command`] of `paths` loaded as the unit's one command.
fn commanded(reply: &str, paths: &[PathBuf; 3]) -> bool {
    let (build, command) = (paths[BUILD].display(), command(paths));
    let loaded = format!("{{ path={build} ; argv[]={command} ; ");
    value(reply, "ExecStart").is_some_and(|exec| exec.starts_with(&loaded))
}

/// The paths of the executable, the configuration and the unit file that `reply` names, for a unit that
/// [`commanded`] takes.
fn paths(reply: &str) -> Option<[PathBuf; 3]> {
    let (words, _) = value(reply, "ExecStart")?
        .strip_prefix("{ path=")?
        .split_once(" ; ignore_")?;
    let (build, words) = words.split_once(" ; argv[]=")?;
    let (_, config) = words.split_once(" run --config ")?;
    let paths = [build, config, value(reply, "FragmentPath")?].map(PathBuf::from);
    let whole = paths.iter().all(|path| path.is_absolute());
    (whole && commanded(reply, &paths)).then_some(paths)
}

/// The unit's state and its `InvocationID` by `reply`.
fn state(reply: &str) -> (Run, &str) {
    let [state, job, id] = ["ActiveState", "Job", "InvocationID"].map(|name| value(reply, name));
    let (Some(state), Some(job), Some(id)) = (state, job, id) else {
        return (Run::Unread, "");
    };
    let run = match state {
        _ if !id.is_empty() && !invocation(id) => Run::Unread,
        _ if !job.is_empty() => Run::Between,
        "active" if id.is_empty() => Run::Unread,
        "active" => Run::Up,
        "activating" => Run::Waiting,
        "inactive" | "failed" => Run::Down,
        _ => Run::Between,
    };
    (run, id)
}

struct Attempt<'a> {
    directory: &'a Path,
    file: File,
    record: Record,
}

impl Attempt<'_> {
    fn line(&mut self, acting: &mut impl Acting, line: &str) -> Result<(), End> {
        let illegal = || nothing(format_args!("the record may not take `{line}` here"));
        self.record.take(line).ok_or_else(illegal)?;
        let appended = acting.append(&mut self.file, &format!("{line}\n"));
        appended.map_err(|error| {
            let text = "the order ended ahead of its next act: make the record writable, and call `replace resume`";
            end(cli::EXIT_UNRECORDED, format_args!("the record: {error}; {text}"))
        })
    }

    /// One read of everything that an act stands on, and the words that show it.
    fn stands(&self, acting: &mut impl Acting) -> (Stands, String) {
        let (head, directory) = (&self.record.head, self.directory);
        // The wait comes ahead of every read, so no act stands behind a read that is older than it.
        let settled = self.record.mark != Mark::Ended(Act::Reload)
            || fs::metadata(&head.paths[CONFIG]).is_ok_and(|meta| acting.settled(meta.ctime()));
        let own = |path: &Path, file: usize, mode: u32| {
            let sha256 = head.incoming[file].sha256.clone();
            known(path) == Ok(Known { sha256, mode })
        };
        let sound = [
            own(&directory.join("build"), BUILD, 0o755),
            own(&head.candidate, CONFIG, head.incoming[CONFIG].mode),
            own(&directory.join("unit"), UNIT, 0o600),
        ];
        let sides = [BUILD, CONFIG, UNIT].map(|file| {
            let Ok(known) = known(&head.paths[file]) else {
                return Side::Unread;
            };
            match (known == head.incoming[file], known == head.outgoing[file]) {
                (true, true) => Side::Both,
                (true, false) => Side::In,
                (false, true) => Side::Out,
                (false, false) => Side::Other,
            }
        });
        let config = file::read(&head.paths[CONFIG], LIMIT, Access::Readable).unwrap_or_default();
        let reply = acting.manager(&SHOW).unwrap_or_default();
        let (run, id) = state(&reply);
        let stands = Stands {
            sides,
            commanded: commanded(&reply, &head.paths),
            limited: ["LimitCORE", "LimitCORESoft"].map(|name| value(&reply, name))
                == [Some("1"); 2],
            run,
            same: id == head.invocation,
            sound,
            settled,
        };
        let ([build, side, unit], format) = (sides.map(term), format(&config));
        let whose = ["another run", "the head's run"][usize::from(stands.same)];
        let shown = format!(
            "configuration {side} of format {format}, executable {build}, unit file {unit}, unit {}, {whose}, \
             InvocationID={id}",
            term(run)
        );
        (stands, shown)
    }

    /// Goes on by the table until it ends the order. An act that fails asks the table again, which begins no act a
    /// third time, so the loop ends.
    fn order(mut self, acting: &mut impl Acting) -> Result<End, End> {
        loop {
            let (stands, shown) = self.stands(acting);
            let last = self.record.last.clone();
            let act = match row(&self.record, &stands) {
                Row::Act(act) => act,
                Row::Ended => {
                    let text = "replaced: read the new run by step 3 of RB-control-plane";
                    return Ok(end(cli::EXIT_OK, format_args!("{text}: {shown}")));
                }
                Row::Returned(cause) => {
                    let text = format!(
                        "nothing was replaced, since {cause}, and the unit runs on the files that stand: {shown}; \
                         take the order again with a new attempt"
                    );
                    return Ok(end(cli::EXIT_RETURNED, text));
                }
                Row::Nothing(cause) => {
                    let directory = self.directory.display();
                    return Err(nothing(format_args!(
                        "{cause}; the record in {directory} ends at `{last}`, and there stand: {shown}"
                    )));
                }
            };
            let name = term(act);
            let line = |step| format!("{step} {name} {}", run::wall_us() / 1_000_000);
            acting.tell(&format!("behind `{last}`: {name}"));
            self.line(acting, &line("begun"))?;
            match acting.act(act, self.directory, &self.record.head) {
                Ok(()) => self.line(acting, &line("ended"))?,
                Err(cause) => acting.tell(&format!("{name} failed: {cause}")),
            }
        }
    }
}

/// The configuration that comes in, from the one read `live` of the file that stands: of the other format, without
/// `replacement` on an upgrade and with the former build's on the way back.
fn derived(begin: &Begin, live: &[u8]) -> Result<Vec<u8>, String> {
    let object = |bytes: &[u8], expected: u32| match file::format(bytes) {
        Ok(stated) if stated == expected => serde_json::from_slice::<Map<String, Value>>(bytes)
            .map_err(|error| file::shape(&error, false)),
        _ => Err(format!(
            "it states format {}, expected {expected}",
            format(bytes)
        )),
    };
    let (was, next) = match begin.former {
        None => (FORMER, FORMAT),
        Some(_) => (FORMAT, FORMER),
    };
    let mut config = object(live, was).map_err(|error| format!("the configuration: {error}"))?;
    config.insert("format".to_owned(), next.into());
    config.remove("replacement");
    if let Some(path) = &begin.former {
        let kept = at(path, object(&read(path)?.0, next))?;
        if let Some(replacement) = kept.get("replacement") {
            config.insert("replacement".to_owned(), replacement.clone());
        }
        let fields = kept.keys().chain(config.keys());
        let differs = fields.filter(|field| kept.get(*field) != config.get(*field));
        let (differs, named): (BTreeSet<String>, _) = (differs.cloned().collect(), &begin.differs);
        if differs != *named {
            let cause = "the configuration that goes back differs from `--former` in the fields";
            return Err(format!(
                "{cause} {differs:?}, and `--differs` names {named:?}"
            ));
        }
    }
    serde_json::to_vec_pretty(&config).map_err(|error| error.to_string())
}

/// Whether `directory` hands a default access list to each file that is made in it.
fn lists(directory: &File) -> io::Result<bool> {
    let (fd, name) = (directory.as_raw_fd(), c"system.posix_acl_default");
    // SAFETY: the borrow keeps the descriptor open, and `name` is NUL-terminated and outlives the call. With a null
    // buffer of length 0 the call writes nothing and returns the attribute's length. The standard library reads no
    // extended attribute.
    let length = unsafe { libc::fgetxattr(fd, name.as_ptr(), std::ptr::null_mut(), 0) };
    let error = io::Error::last_os_error();
    match error.raw_os_error() {
        _ if length >= 0 => Ok(true),
        Some(libc::ENODATA | libc::EOPNOTSUPP) => Ok(false),
        _ => Err(error),
    }
}

/// Makes the attempt's directory, this process's user's, which the service's group passes and does not list, in a
/// directory that nobody but root or that user writes.
fn directory(path: &Path, group: u32) -> Result<(), String> {
    let name = path.file_name().and_then(OsStr::to_str).unwrap_or_default();
    let plain = |byte: u8| byte.is_ascii_alphanumeric() || b"_-".contains(&byte);
    let plain = (1..=64).contains(&name.len()) && name.bytes().all(plain);
    let cause = "its name is not 1 to 64 letters, digits, `_` and `-`";
    holds(path, plain, cause)?;
    let above = at(path, fs::metadata(parent(path)))?;
    let owned = [0, at(path, file::user())?].contains(&above.uid()) && above.mode() & 0o022 == 0;
    holds(path, owned, "another user can write the directory above it")?;
    at(path, DirBuilder::new().mode(0o700).create(path))?;
    let made = at(path, File::open(path))?;
    let free = !at(path, lists(&made))?;
    holds(path, free, "it took a default access list from above")?;
    at(path, fchown(&made, None, Some(group)))?;
    at(path, made.set_permissions(Permissions::from_mode(0o710)))
}

/// Makes the attempt: its directory with its copies, its configuration beside the one that stands, the `verdict`
/// (CHECKED-COPY) and, last, the head of its record.
fn prepared<'a>(
    order: &'a Order,
    begin: &Begin,
    acting: &mut impl Acting,
) -> Result<Attempt<'a>, End> {
    let attempt = &order.attempt;
    let own = |name: &str| attempt.join(name);
    let named = |file: &Path, read: &str, asked: &str| match read == asked {
        true => Ok(()),
        false => {
            let cause = format!("{} has SHA-256 {read}, not {asked}", file.display());
            Err(refusal(cli::EXIT_DIGEST, cause))
        }
    };
    let unfit = "the service manager names no one command `<executable> run --config <file>`";
    let paths = paths(&acting.manager(&SHOW)?).ok_or(unfit.to_owned())?;
    let build = known(&paths[BUILD])?;
    named(&paths[BUILD], &build.sha256, &begin.outgoing)?;
    let ((live, config), (former, unit)) = (read(&paths[CONFIG])?, read(&paths[UNIT])?);
    let (next, (incoming, _)) = (derived(begin, &live)?, read(&begin.unit)?);
    let (lines, command) = (String::from_utf8_lossy(&incoming), command(&paths));
    for (name, expected) in [("ExecStart=", command.as_str()), ("LimitCORE=", "1")] {
        let stated = lines.lines().filter_map(|line| line.strip_prefix(name));
        let cause = format!("it states no one line `{name}{expected}`");
        holds(&begin.unit, stated.eq([expected]), &cause)?;
    }

    directory(attempt, acting.service().1)?;
    let copy = copied(&begin.build, &own("build"), Some(0o755))?;
    named(&begin.build, &copy, &begin.sha256)?;
    let kept = copied(&paths[BUILD], &own("former.build"), None)?;
    named(&paths[BUILD], &kept, &begin.outgoing)?;
    written(&own("unit"), &incoming)?;
    written(&own("former.config"), &live)?;
    written(&own("former.unit"), &former)?;
    let candidate = beside(&paths[CONFIG], attempt);
    let (file, mode) = (
        written(&candidate, &next)?,
        Permissions::from_mode(config.mode),
    );
    let live = at(attempt, fs::metadata(&paths[CONFIG]))?;
    let owned = fchown(&file, Some(live.uid()), Some(live.gid()));
    at(&candidate, owned.and_then(|()| file.set_permissions(mode)))?;
    at(&candidate, file.sync_all())?;
    synced(parent(&candidate)).and_then(|()| synced(parent(attempt)))?;
    let (lines, errors) = (own("verdict.out"), own("verdict.err"));
    let outputs = [written(&lines, b"")?, written(&errors, b"")?];
    let verdict = acting.verdict(&own("build"), &candidate, outputs)?;
    let line = format!("verdict {verdict}");
    acting.tell(&line);
    holds(&errors, [0, 5].contains(&verdict), &line)?;
    let reply = acting.manager(&SHOW)?;
    let (run, id) = state(&reply);
    let steady = matches!(run, Run::Up | Run::Waiting | Run::Down);
    let cause = format!("the unit reads {}", term(run));
    holds(&paths[UNIT], steady, &cause)?;
    // Behind a stop the service manager keeps the `InvocationID` of a unit that another loaded unit refers to, as
    // an enabled one. Without it no act behind the stop could tell the attempt's own run from another.
    let kept = run == Run::Down || value(&reply, "UnitFileState") == Some("enabled");
    holds(&paths[UNIT], kept, "the unit runs and is not enabled")?;
    if begin.tries {
        let judge =
            "on the configuration that comes in, for a person to judge; nothing was replaced";
        return Err(end(cli::EXIT_JUDGED, format_args!("{line} {judge}")));
    }
    let known = |sha256, mode| Known { sha256, mode };
    let record = Record::new(Head {
        replace: FORM,
        way_back: begin.former.is_some(),
        incoming: [
            known(copy, 0o755),
            known(sha256_hex(&next), config.mode),
            known(sha256_hex(&incoming), 0o644),
        ],
        outgoing: [build, config, unit],
        paths,
        candidate,
        unit: run,
        invocation: id.to_owned(),
        verdict,
        ruled_out: order.ruled_out.clone(),
    });
    let mut file = written(&own("record"), b"")?;
    at(&own("record"), acting.append(&mut file, &record.opening()))?;
    synced(attempt)?;
    let directory = attempt;
    Ok(Attempt {
        directory,
        file,
        record,
    })
}

/// The attempt that the record in `order.attempt` holds, with a ruling of this call written into it. What stands at
/// the three paths is synced first, so that a rename which a cut left unsynced is as durable as one that ended.
fn resumed<'a>(order: &'a Order, acting: &mut impl Acting) -> Result<Attempt<'a>, End> {
    let (directory, path) = (&order.attempt, order.attempt.join("record"));
    let bytes = at(&path, file::read(&path, LIMIT, Access::Private)).map_err(nothing)?;
    let torn = "it holds no whole head, a line that is cut short or a line out of the order";
    let record = at(&path, Record::read(&bytes).ok_or(torn)).map_err(nothing)?;
    let file = at(&path, OpenOptions::new().append(true).open(&path)).map_err(nothing)?;
    let builds = [&record.head.incoming, &record.head.outgoing].map(|files| files[BUILD].clone());
    let paths = record.head.paths.clone();
    let mut attempt = Attempt {
        directory,
        file,
        record,
    };
    if let Some(Ruling { sha256, by }) = &order.ruled_out {
        let named = builds.iter().any(|build| build.sha256 == *sha256);
        holds(directory, named, "`--ruled-out` names neither build of it")?;
        attempt.line(acting, &format!("ruled-out {sha256} by {by}"))?;
    }
    for path in &paths {
        let standing = synced(path).and_then(|()| synced(parent(path)));
        standing.map_err(nothing)?;
    }
    Ok(attempt)
}

/// Takes the lock of the unit's hold file (ONE-LOCK). It goes on only where the command line names the digest of
/// the file's text, in which a person found no hold that stands.
fn locked(order: &Order) -> Result<File, End> {
    let lock = &order.lock;
    let file = at(lock, file::regular(lock))?;
    let taken = file.try_lock();
    if matches!(taken, Err(TryLockError::WouldBlock)) {
        let cause = format!("another process holds the lock on {}", lock.display());
        return Err(refusal(cli::EXIT_LOCKED, cause));
    }
    at(lock, taken)?;
    let (named, held) = (at(lock, fs::metadata(lock))?, at(lock, file.metadata())?);
    let mut bytes = Vec::new();
    at(lock, (&file).read_to_end(&mut bytes))?;
    let same = (named.dev(), named.ino()) == (held.dev(), held.ino());
    let whole = same && bytes.starts_with(HOLDS) && bytes.ends_with(b"\n");
    holds(lock, whole, "it is not whole, which stands as a hold")?;
    let digest = sha256_hex(&bytes);
    if order.no_hold.as_ref() == Some(&digest) {
        return Ok(file);
    }
    let judge = "the holds above are a person's to judge, and nothing was made: where none of them stands, call again";
    let End { code, text } = end(
        cli::EXIT_JUDGED,
        format_args!("{judge} with `--no-hold-stands {digest}`"),
    );
    let text = String::from_utf8_lossy(&bytes).into_owned() + &text;
    Err(End { code, text })
}

/// Runs `order` on the host `acting` under the unit's lock.
pub fn replace(order: &Order, acting: &mut impl Acting) -> End {
    let mut ordered = || {
        let _lock = locked(order)?;
        match &order.begin {
            Some(begin) => prepared(order, begin, acting)?.order(acting),
            None => resumed(order, acting)?.order(acting),
        }
    };
    let (Ok(end) | Err(end)) = ordered();
    end
}

/// Runs the word as root on this host, prints its end and returns the status to end with.
pub fn word(order: &Order) -> u8 {
    let root = match file::user() {
        Ok(0) => Real::find(),
        _ => Err("`replace` runs as root alone".to_owned()),
    };
    told(&root.map_or_else(End::from, |mut real| replace(order, &mut real)))
}

/// Prints `end`, on standard output where the unit runs as an order leaves it or a person has the holds to judge, and
/// returns its status.
pub fn told(end: &End) -> u8 {
    if [cli::EXIT_OK, cli::EXIT_RETURNED, cli::EXIT_JUDGED].contains(&end.code) {
        let stands = end.text.trim_end();
        return cli::reported(end.text.as_bytes(), end.code, format_args!("; {stands}"));
    }
    let _ = io::stderr().write_all(end.text.as_bytes());
    end.code
}

#[cfg(test)]
#[path = "replace_tests.rs"]
mod tests;
