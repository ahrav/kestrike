//! Every path through this module must leave owners unsignaled: on a host without an IOMMU, a drive can still
//! write to memory after its owner dies.

use std::ffi::OsString;
use std::fs::{DirBuilder, File, Metadata, OpenOptions, Permissions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use super::gate::{Act, Gate, Heard};
use crate::environ::{self, Environ};
use crate::measure::{input, sha256};
use crate::process::{self, Interrupt, Overlong};
use crate::text::escaped;

pub(super) const CPUS_BELOW: u32 = 128;
const MASK_WORDS: usize = 128;
const WORD_MAX_BYTES: u64 = 64;
const LOOK: Duration = Duration::from_millis(50);
const GATE_ENDS_WITHIN: Duration = Duration::from_secs(1);
pub(super) const OWN: [&str; 5] = [
    "KESTRIKE_CELL_DEVICE",
    "KESTRIKE_CELL_ADMITTED_SERIAL",
    "KESTRIKE_CELL_STATE",
    "KESTRIKE_CELL_STEP",
    "KESTRIKE_CELL_HUGEPAGES",
];
pub(super) const LOCAL: [&str; 2] = ["KESTRIKE_CELL_VOLUME", "KESTRIKE_CELL_SERIAL"];
pub(super) const KIND: &str = "KESTRIKE_CELL_KIND";
const VOLUME_DIGITS: usize = 17;
const SAID_MAX_BYTES: u64 = 1024;
const ASK_AGAIN: Duration = Duration::from_millis(200);
const FREE_WITHIN_US: u64 = 180_000_000;
const FREE_ASKS: u32 = 2;

#[derive(Clone)]
pub(in super::super) struct Owner {
    pub(in super::super) device: String,
    pub(in super::super) serial: String,
    pub(in super::super) cpus: Vec<u32>,
}

pub(in super::super) struct Asked {
    pub(in super::super) program: OsString,
    pub(in super::super) args: Vec<OsString>,
    pub(in super::super) environ: Environ,
    pub(in super::super) owners: Vec<Owner>,
    pub(in super::super) dir: PathBuf,
    pub(in super::super) pages: u64,
    pub(in super::super) words: &'static [&'static str],
    pub(in super::super) load_at_us: u64,
    pub(in super::super) limit_us: u64,
}

#[derive(Default)]
pub(in super::super) struct Ended {
    pub(in super::super) state: PathBuf,
    pub(in super::super) pid: Option<u32>,
    pub(in super::super) exit: Option<i32>,
    pub(in super::super) signal: Option<i32>,
    pub(in super::super) unread: Option<String>,
}

impl Ended {
    fn fault(&self) -> Option<String> {
        self.pid?;
        match (&self.unread, self.exit, self.signal) {
            (Some(why), ..) => Some(format!(": {why}")),
            (None, Some(0), _) => None,
            (None, exit, signal) => Some(format!(" ended with exit {exit:?}, signal {signal:?}")),
        }
    }
}

pub(in super::super) struct Ran {
    pub(in super::super) owners: Vec<Ended>,
    pub(in super::super) released_us: Vec<(&'static str, u64)>,
    pub(in super::super) refusal: Option<String>,
    pub(in super::super) asks: u32,
}

struct Started {
    child: Child,
    go: Option<Sender<&'static str>>,
}

fn kept(descriptor: RawFd) -> io::Result<()> {
    // SAFETY: For `F_SETFD`, `fcntl` takes the descriptor flags by value as a `libc::c_int`.
    match unsafe { libc::fcntl(descriptor, libc::F_SETFD, 0) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

fn mask(cpus: &[u32]) -> io::Result<[u64; MASK_WORDS]> {
    let mut set = [0_u64; MASK_WORDS];
    for cpu in cpus {
        if *cpu >= CPUS_BELOW {
            let why = format!("processor {cpu} is not below {CPUS_BELOW}");
            return Err(io::Error::other(why));
        }
        set[*cpu as usize / 64] |= 1 << (cpu % 64);
    }
    Ok(set)
}

fn placed(command: &mut Command, cpus: &[u32], gate: [RawFd; 2]) -> io::Result<()> {
    let set = mask(cpus)?;
    let hook = move || {
        // SAFETY: `sched_setaffinity` reads `size_of_val(&set)` bytes of `set`, which the closure owns. The
        // kernel's mask is a list of `unsigned long`, which is `u64` on a 64-bit target.
        let bound = unsafe { libc::sched_setaffinity(0, size_of_val(&set), set.as_ptr().cast()) };
        if bound != 0 {
            return Err(io::Error::last_os_error());
        }
        let mut held = [0_u64; MASK_WORDS];
        // SAFETY: `sched_getaffinity` writes at most `size_of_val(&held)` bytes into `held`.
        let read =
            unsafe { libc::sched_getaffinity(0, size_of_val(&held), held.as_mut_ptr().cast()) };
        if read != 0 {
            return Err(io::Error::last_os_error());
        }
        if held != set {
            return Err(io::Error::from_raw_os_error(libc::EINVAL));
        }
        // SAFETY: `SIG_IGN` is a valid disposition for `SIGPIPE`.
        if unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) } == libc::SIG_ERR {
            return Err(io::Error::last_os_error());
        }
        gate.into_iter().try_for_each(kept)
    };
    // SAFETY: `hook` runs in the child between `fork` and `exec`. It calls `sched_setaffinity`,
    // `sched_getaffinity` and `signal`, reads `errno` on syscall failure, and passes each `gate`
    // descriptor to `kept` until one fails.
    unsafe { command.pre_exec(hook) };
    Ok(())
}

type Said = Sender<(usize, Heard)>;

fn heard(at: usize, ready: io::PipeReader, most: usize, said: &Said) {
    let mut ready = BufReader::new(ready);
    for _ in 0..=most {
        let mut line = Vec::new();
        let mut next = (&mut ready).take(WORD_MAX_BYTES);
        let read = next.read_until(b'\n', &mut line);
        let text = String::from_utf8_lossy(&line);
        let heard = match (read, text.strip_suffix('\n')) {
            (Ok(0), _) => break,
            (Ok(_), Some(word)) => Heard::Word(word.to_owned()),
            (Ok(_), None) => Heard::Fault(format!("wrote {text:?} with no line feed")),
            (Err(error), _) => Heard::Fault(format!("has a gate that is not read: {error}")),
        };
        let _ = said.send((at, heard));
    }
    let _ = io::copy(&mut ready, &mut io::sink());
    let _ = said.send((at, Heard::End));
}

fn told(at: usize, mut go: io::PipeWriter, words: &Receiver<&'static str>, said: &Said) {
    for word in words {
        let took = go.write_all(format!("{word}\n").as_bytes());
        let untaken = |error: io::Error| Heard::Untaken(error.to_string());
        let _ = said.send((at, took.map_or_else(untaken, |()| Heard::Took)));
    }
}

fn local(kind: &str, serial: &str) -> [Option<String>; 2] {
    let digits = serial.strip_prefix("vol").unwrap_or_default();
    let volume = !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_hexdigit());
    if kind == "hdd" && volume {
        return [Some(serial.to_owned()), None];
    }
    let digest = sha256::hex(serial.as_bytes());
    let name = format!("vol-{}", &digest[..VOLUME_DIGITS]);
    [Some(name), Some(serial.to_owned())]
}

fn first_line(path: &Path) -> Option<String> {
    let mut held = Vec::new();
    let file = input::open_regular(path).ok()?;
    file.take(SAID_MAX_BYTES).read_to_end(&mut held).ok()?;
    let text = String::from_utf8_lossy(&held);
    let mut lines = text.lines().filter(|line| !line.trim().is_empty());
    lines.next().map(escaped)
}

fn private(path: &Path) -> io::Result<File> {
    DirBuilder::new().mode(0o700).create(path)?;
    let mut options = OpenOptions::new();
    let flags = libc::O_DIRECTORY | libc::O_NOFOLLOW;
    let dir = options.read(true).custom_flags(flags).open(path)?;
    dir.set_permissions(Permissions::from_mode(0o700))?;
    Ok(dir)
}

fn arrived(interrupt: &Interrupt) -> Option<String> {
    let signal = interrupt.recorded()?;
    Some(format!("signal {signal} arrived"))
}

fn stopped(now: &io::Result<u64>, end_us: u64, interrupt: &Interrupt) -> Option<String> {
    if let Err(error) = now {
        return Some(format!("the monotonic clock is not read: {error}"));
    }
    let late = now.as_ref().is_ok_and(|now| *now >= end_us);
    arrived(interrupt).or_else(|| late.then(|| "the command reached its limit".to_owned()))
}

fn output(dir: &Path, name: String) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true).mode(0o600);
    options.open(dir.join(name))
}

pub(super) type Ask<'a> = &'a dyn Fn(&str) -> io::Result<Option<String>>;
pub(super) type Clock<'a> = &'a dyn Fn() -> io::Result<u64>;

impl Asked {
    fn freed(
        &self,
        now_us: Clock<'_>,
        held: Ask<'_>,
        interrupt: &Interrupt,
    ) -> (u32, Option<String>) {
        let (mut asks, mut free) = (0, 0);
        let end_us = now_us().map(|now| now.saturating_add(FREE_WITHIN_US));
        loop {
            asks += 1;
            let holders = self.owners.iter().map(|owner| match held(&owner.device) {
                Ok(holder) => {
                    holder.map(|by| format!("the drive {} is held by {by}", owner.serial))
                }
                Err(error) => Some(format!("who holds {} is not read: {error}", owner.serial)),
            });
            let holder = holders.flatten().next();
            free = if holder.is_none() { free + 1 } else { 0 };
            if free == FREE_ASKS {
                return (asks, None);
            }
            if let Some(why) = arrived(interrupt) {
                return (asks, Some(why));
            }
            let late = match (&end_us, now_us()) {
                (Ok(end), Ok(now)) => now >= *end,
                _ => true,
            };
            if late {
                let why = holder.unwrap_or("no time is left to ask again".to_owned());
                return (
                    asks,
                    Some(format!("{why}, at each of {asks} asks to the last")),
                );
            }
            std::thread::sleep(ASK_AGAIN);
        }
    }

    fn state(&self, at: usize) -> PathBuf {
        self.dir.join(format!("owner-{at}"))
    }

    fn started(&self, at: usize, said: &Said) -> io::Result<Started> {
        let (owner, state) = (&self.owners[at], self.state(at));
        private(&state)?;
        let (out, err) = (format!("owner-{at}.out"), format!("owner-{at}.err"));
        let (out, err) = (output(&self.dir, out)?, output(&self.dir, err)?);
        let ((go, go_writer), (ready_reader, ready)) = (io::pipe()?, io::pipe()?);
        let gate = [go.as_raw_fd(), ready.as_raw_fd()];
        let own: [OsString; OWN.len()] = [
            owner.device.clone().into(),
            owner.serial.clone().into(),
            state.into_os_string(),
            format!("{},{}", gate[0], gate[1]).into(),
            self.pages.to_string().into(),
        ];
        let kind = environ::get(&self.environ, KIND).and_then(|kind| kind.to_str());
        let local = kind.map(|kind| local(kind, &owner.serial));
        let local = LOCAL.into_iter().zip(local.into_iter().flatten());
        let local: Vec<_> = local
            .filter_map(|(name, value)| Some((name, value?)))
            .collect();
        let mut streams = Some((out, err));
        let mut set = |command: &mut Command| {
            let (out, err) = streams.take().ok_or(io::Error::other("a second start"))?;
            command
                .args(&self.args)
                .envs(OWN.into_iter().zip(&own))
                .envs(local.iter().cloned())
                .stdin(Stdio::null())
                .stdout(out)
                .stderr(err);
            process::session(command);
            placed(command, &owner.cpus, gate)
        };
        let (most, hears, tells) = (self.words.len(), said.clone(), said.clone());
        let (go_words, words) = mpsc::channel();
        let reads = move || heard(at, ready_reader, most, &hears);
        std::thread::Builder::new().spawn(reads)?;
        let writes = move || told(at, go_writer, &words, &tells);
        std::thread::Builder::new().spawn(writes)?;
        let (program, environ) = (&self.program, &self.environ);
        let child = process::spawned_hooked(program, environ, Overlong::Refused, &mut set)?;
        let go = Some(go_words);
        Ok(Started { child, go })
    }

    fn ended(&self, at: usize, owner: Option<&mut Started>, left: io::Result<Duration>) -> Ended {
        let mut ended = Ended {
            state: self.state(at),
            ..Ended::default()
        };
        let Some(Started { child, .. }) = owner else {
            return ended;
        };
        ended.pid = Some(child.id());
        let limit = left.as_ref().map_or(Duration::ZERO, |left| *left);
        ended.unread = match process::exited_within(child, limit, None) {
            Ok(Some(status)) => {
                (ended.exit, ended.signal) = (status.code(), status.signal());
                None
            }
            Ok(None) => Some(match left {
                Ok(_) => "it still ran at the last look".to_owned(),
                Err(error) => format!("it still ran, and the monotonic clock is not read: {error}"),
            }),
            Err(error) => Some(format!("its exit is not read: {error}")),
        };
        ended
    }

    fn stepped(
        &self,
        gate: &mut Gate,
        started: &mut [Started],
        look: &dyn Fn(&mut Gate) -> u64,
        (hears, end_us): (&Receiver<(usize, Heard)>, u64),
    ) -> Option<String> {
        let mut refusal = None;
        loop {
            let mut now = look(gate);
            for (at, owner) in started.iter_mut().enumerate() {
                let exited = !gate.ended(at) && matches!(owner.child.try_wait(), Ok(Some(_)));
                let seen = Instant::now();
                while exited && !gate.ended(at) {
                    let left = GATE_ENDS_WITHIN.saturating_sub(seen.elapsed());
                    match hears.recv_timeout(left) {
                        Ok((at, heard)) => gate.heard(at, heard),
                        Err(_) => {
                            let open = "exited and left its gate open".to_owned();
                            gate.heard(at, Heard::Fault(open));
                            gate.heard(at, Heard::End);
                        }
                    }
                }
                if exited {
                    now = look(gate);
                }
            }
            match gate.act(now) {
                Act::Done => return refusal,
                Act::Send(at, word) => {
                    let go = &mut started[at].go;
                    let _ = go.as_ref().map(|go| go.send(word));
                    if self.words.last() == Some(&word) {
                        *go = None;
                    }
                }
                Act::Close(why) => {
                    started.iter_mut().for_each(|owner| owner.go = None);
                    refusal = Some(why);
                }
                Act::Wait(_) if now >= end_us => return refusal,
                Act::Wait(early) => {
                    let left = early.unwrap_or(u64::MAX).min(end_us - now);
                    let left = LOOK.min(Duration::from_micros(left));
                    if let Ok((at, heard)) = hears.recv_timeout(left) {
                        gate.heard(at, heard);
                    }
                }
            }
        }
    }

    pub(super) fn ran(
        &self,
        now_us: Clock<'_>,
        held: Ask<'_>,
        interrupt: &Interrupt,
    ) -> io::Result<Ran> {
        let now = now_us()?;
        if self.load_at_us >= now.saturating_add(self.limit_us) {
            let (at, limit) = (self.load_at_us, self.limit_us);
            let why = format!("--load-at-us {at} is no instant within {limit} us of {now}");
            return Err(io::Error::other(why));
        }
        let dir = private(&self.dir)?;
        let mut gate = Gate::new(self.owners.len(), self.words, self.load_at_us);
        let (asks, still) = self.freed(now_us, held, interrupt);
        gate.close(still);
        let end_us = now_us().unwrap_or(now).saturating_add(self.limit_us);
        let (said, hears) = mpsc::channel();
        let look = |gate: &mut Gate| {
            let now = now_us();
            gate.close(stopped(&now, end_us, interrupt));
            hears
                .try_iter()
                .for_each(|(at, heard)| gate.heard(at, heard));
            now.unwrap_or(end_us)
        };
        let mut started = Vec::new();
        for at in 0..self.owners.len() {
            look(&mut gate);
            match gate.is_open().then(|| self.started(at, &said)) {
                Some(Ok(owner)) => started.push(owner),
                Some(Err(error)) => gate.close(format!("owner {at} does not start: {error}")),
                None => break,
            }
        }
        (started.len()..self.owners.len()).for_each(|at| gate.heard(at, Heard::End));
        let refusal = self.stepped(&mut gate, &mut started, &look, (&hears, end_us));
        let owners = (0..self.owners.len()).map(|at| {
            let left = now_us().map(|now| Duration::from_micros(end_us.saturating_sub(now)));
            self.ended(at, started.get_mut(at), left)
        });
        let owners: Vec<Ended> = owners.collect();
        let named = |place: io::Result<Metadata>| place.map(|meta| (meta.dev(), meta.ino())).ok();
        let moved = named(self.dir.symlink_metadata()) != named(dir.metadata());
        let faults = owners.iter().zip(&self.owners).enumerate();
        let mut faults = faults.filter_map(|(at, (ended, owner))| {
            Some(format!("owner {at} of {}{}", owner.serial, ended.fault()?))
        });
        let refusal = refusal
            .or_else(|| faults.next())
            .or_else(|| arrived(interrupt))
            .or_else(|| moved.then(|| format!("{:?} names another directory now", self.dir)));
        let said = |at: usize| Some((at, first_line(&self.dir.join(format!("owner-{at}.err")))?));
        let failed = (0..owners.len()).filter(|at| owners[*at].fault().is_some());
        let line = failed.filter_map(said).next();
        let line =
            line.map(|(at, said)| format!("; the first line of owner {at}'s error is: {said}"));
        Ok(Ran {
            refusal: refusal.map(|why| why + &line.unwrap_or_default()),
            owners,
            released_us: gate.opened(),
            asks,
        })
    }
}

#[cfg(test)]
#[path = "owners_tests.rs"]
mod tests;
