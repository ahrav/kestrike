use std::ffi::{OsStr, OsString};
use std::fs::{DirBuilder, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::Duration;

use super::gate::{Act, Gate, Heard};
use crate::environ::{self, Environ};
use crate::measure::sha256;
use crate::process::{self, INTERRUPT, Overlong};
use crate::text::escaped;

pub(super) const CPUS_BELOW: u32 = 128;
const WORD_MAX_BYTES: u64 = 64;
const LOOK: Duration = Duration::from_millis(50);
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

pub(in super::super) struct Ended {
    pub(in super::super) state: PathBuf,
    pub(in super::super) pid: Option<u32>,
    pub(in super::super) exit: Option<i32>,
    pub(in super::super) signal: Option<i32>,
}

pub(in super::super) struct Ran {
    pub(in super::super) owners: Vec<Ended>,
    pub(in super::super) released_us: Vec<(&'static str, u64)>,
    pub(in super::super) refusal: Option<String>,
    pub(in super::super) asks: u32,
}

struct Started {
    child: Child,
    go: Option<io::PipeWriter>,
}

fn kept(descriptor: RawFd) -> io::Result<()> {
    // SAFETY: For `F_SETFD`, `fcntl` takes the descriptor flags by value as a `libc::c_int`.
    match unsafe { libc::fcntl(descriptor, libc::F_SETFD, 0) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

fn placed(command: &mut Command, cpus: &[u32], gate: [RawFd; 2]) {
    let mut set = [0_u64; CPUS_BELOW as usize / 64];
    for cpu in cpus {
        set[*cpu as usize / 64] |= 1 << (cpu % 64);
    }
    let hook = move || {
        // SAFETY: The closure keeps `set` alive through `sched_setaffinity` and passes its size in
        // bytes.
        let bound = unsafe { libc::sched_setaffinity(0, size_of_val(&set), set.as_ptr().cast()) };
        if bound != 0 {
            return Err(io::Error::last_os_error());
        }
        gate.into_iter().try_for_each(kept)
    };
    // SAFETY: `hook` makes only `sched_setaffinity` and `fcntl` calls and allocates nothing.
    unsafe { command.pre_exec(hook) };
}

fn heard(at: usize, ready: io::PipeReader, said: &Sender<(usize, Heard)>) {
    let mut ready = BufReader::new(ready);
    loop {
        let mut line = Vec::new();
        let read = (&mut ready)
            .take(WORD_MAX_BYTES)
            .read_until(b'\n', &mut line);
        let word = line.strip_suffix(b"\n");
        let heard = match (read, word) {
            (Ok(_), Some(word)) => Heard::Word(String::from_utf8_lossy(word).into_owned()),
            (Ok(_), None) if !line.is_empty() => {
                Heard::Word(String::from_utf8_lossy(&line).into_owned())
            }
            _ => Heard::End,
        };
        let ended = matches!(heard, Heard::End);
        if said.send((at, heard)).is_err() || ended {
            return;
        }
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
    let read = File::open(path).and_then(|file| file.take(SAID_MAX_BYTES).read_to_end(&mut held));
    let text = String::from_utf8_lossy(&held);
    let line = text.lines().find(|line| !line.trim().is_empty())?;
    read.is_ok().then(|| escaped(line))
}

fn output(dir: &Path, name: String) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true).mode(0o600);
    options.open(dir.join(name))
}

pub(super) type Ask<'a> = &'a dyn Fn(&str) -> io::Result<Option<String>>;

impl Asked {
    fn freed(&self, now_us: &dyn Fn() -> io::Result<u64>, held: Ask<'_>) -> (u32, Option<String>) {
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
            if let Some(signal) = INTERRUPT.recorded() {
                return (asks, Some(format!("signal {signal} arrived")));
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

    fn started(&self, at: usize, said: &Sender<(usize, Heard)>) -> io::Result<Started> {
        let (owner, state) = (&self.owners[at], self.state(at));
        DirBuilder::new().mode(0o700).create(&state)?;
        let (out, err) = (format!("owner-{at}.out"), format!("owner-{at}.err"));
        let (out, err) = (output(&self.dir, out)?, output(&self.dir, err)?);
        let ((go, go_writer), (ready_reader, ready)) = (io::pipe()?, io::pipe()?);
        let gate = [go.as_raw_fd(), ready.as_raw_fd()];
        let mut environ = self.environ.clone();
        let step = format!("{},{}", gate[0], gate[1]);
        let own = [
            owner.device.clone().into(),
            owner.serial.clone().into(),
            state.into_os_string(),
            step.into(),
            self.pages.to_string().into(),
        ];
        for (name, value) in OWN.into_iter().zip(own) {
            environ::set(&mut environ, name, value);
        }
        let kind = environ::get(&environ, KIND).and_then(|kind| kind.to_str());
        let local = kind.map(|kind| local(kind, &owner.serial));
        for (name, value) in LOCAL.into_iter().zip(local.into_iter().flatten()) {
            if let Some(value) = value {
                environ::set(&mut environ, name, value.into());
            }
        }
        let mut streams = Some((out, err));
        let mut set = |command: &mut Command| {
            let (out, err) = streams.take().ok_or(io::Error::other("a second start"))?;
            command.args(&self.args).process_group(0);
            command.stdin(Stdio::null()).stdout(out).stderr(err);
            placed(command, &owner.cpus, gate);
            Ok(())
        };
        let program: &OsStr = &self.program;
        let child = process::spawned_hooked(program, &environ, Overlong::Refused, &mut set)?;
        let said = said.clone();
        std::thread::spawn(move || heard(at, ready_reader, &said));
        Ok(Started {
            child,
            go: Some(go_writer),
        })
    }

    pub(super) fn ran(
        &self,
        now_us: &dyn Fn() -> io::Result<u64>,
        held: Ask<'_>,
    ) -> io::Result<Ran> {
        DirBuilder::new().mode(0o700).create(&self.dir)?;
        let (asks, still) = self.freed(now_us, held);
        let end_us = now_us()?.saturating_add(self.limit_us);
        let (said, hears) = mpsc::channel();
        let mut gate = Gate::new(self.owners.len(), self.words, self.load_at_us);
        let mut started = Vec::new();
        let starts = if still.is_some() {
            0
        } else {
            self.owners.len()
        };
        if let Some(why) = still {
            gate.close(why);
            (0..self.owners.len()).for_each(|at| gate.heard(at, Heard::End));
        }
        for at in 0..starts {
            match self.started(at, &said) {
                Ok(owner) => started.push(owner),
                Err(error) => {
                    gate.close(format!("owner {at} does not start: {error}"));
                    (at..self.owners.len()).for_each(|at| gate.heard(at, Heard::End));
                    break;
                }
            }
        }
        let (mut released_us, mut refusal) = (Vec::new(), None);
        loop {
            let now = now_us();
            let now = now.unwrap_or_else(|error| {
                gate.close(format!("the monotonic clock is not read: {error}"));
                end_us
            });
            if let Some(signal) = INTERRUPT.recorded() {
                gate.close(format!("signal {signal} arrived"));
            }
            if now >= end_us {
                gate.close("the command reached its limit".to_owned());
            }
            match gate.act(now) {
                Act::Done => break,
                Act::Release(word) => {
                    released_us.push((word, now));
                    for (at, owner) in started.iter_mut().enumerate() {
                        let line = format!("{word}\n");
                        let go = owner.go.as_mut().map(|go| go.write_all(line.as_bytes()));
                        if let Some(Err(error)) = go {
                            gate.close(format!("owner {at} takes no word {word}: {error}"));
                        }
                    }
                }
                Act::Close(why) => {
                    started.iter_mut().for_each(|owner| owner.go = None);
                    refusal = Some(why);
                }
                Act::Wait(_) if now >= end_us => break,
                Act::Wait(early) => {
                    let left = early.unwrap_or(u64::MAX).min(end_us - now);
                    match hears.recv_timeout(LOOK.min(Duration::from_micros(left))) {
                        Ok((at, heard)) => gate.heard(at, heard),
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
            }
        }
        let mut owners = Vec::new();
        for (at, owner) in self.owners.iter().enumerate() {
            let mut ended = Ended {
                state: self.state(at),
                pid: None,
                exit: None,
                signal: None,
            };
            if let Some(Started { child, .. }) = started.get_mut(at) {
                ended.pid = Some(child.id());
                let left = end_us.saturating_sub(now_us().unwrap_or(end_us));
                let limit = Duration::from_micros(left);
                match process::exited_within(child, limit, None) {
                    Ok(Some(status)) => {
                        (ended.exit, ended.signal) = (status.code(), status.signal());
                    }
                    other => {
                        let why = other.err().map_or("it still runs".to_owned(), |error| {
                            format!("its exit is not read: {error}")
                        });
                        let why = format!("owner {at} of {}: {why}", owner.serial);
                        refusal.get_or_insert(why);
                    }
                }
                if ended.exit != Some(0) && refusal.is_none() {
                    let how = format!("exit {:?}, signal {:?}", ended.exit, ended.signal);
                    refusal = Some(format!("owner {at} of {} ended with {how}", owner.serial));
                }
            }
            owners.push(ended);
        }
        let failed = |ended: &Ended| ended.pid.is_some() && ended.exit != Some(0);
        let said = |at: usize| Some((at, first_line(&self.dir.join(format!("owner-{at}.err")))?));
        let failed = (0..owners.len()).filter(|at| failed(&owners[*at]));
        if let (Some(why), Some((at, line))) = (&mut refusal, failed.filter_map(said).next()) {
            *why = format!("{why}; the first line of owner {at}'s error is: {line}");
        }
        Ok(Ran {
            owners,
            released_us,
            refusal,
            asks,
        })
    }
}

#[cfg(test)]
#[path = "owners_tests.rs"]
mod tests;
