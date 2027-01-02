#![cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]

use std::ffi::CString;
use std::fs::{self, DirBuilder, File, Permissions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::measure::reader::{Value, parse};
use kestrike_tools::python::hexdigest;
use kestrike_tools::temp_dir::make_temp_dir;

use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const COMMIT: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f901a2b3c4";
const SPAN: u64 = 1 << 30;
const RESERVE_S: u64 = 365;
const PREFILL_S: u64 = 1;
const TIMED_S: u64 = 8;
const NEED_S: u64 = PREFILL_S + TIMED_S;
const MARGIN_MAX_S: u64 = 128;
const FILES: [&str; 5] = [
    "cell-job",
    "cell-receipt",
    "cell-record",
    "cell-samples",
    "cell-workload",
];
const MEMBERS: [&str; 17] = [
    "form",
    "run",
    "kind",
    "class",
    "commit",
    "tools_sha256",
    "workload_sha256",
    "targets_sha256",
    "samples_sha256",
    "job_sha256",
    "arguments",
    "device",
    "output_sha256",
    "status",
    "fio_version",
    "measures",
    "exit",
];
const RECEIPT_MEMBERS: [&str; 5] = [
    "job_sha256",
    "arguments",
    "device",
    "output_sha256",
    "status",
];

/// The stand-in writes the device word it was handed into the fixture `report` as the global file name,
/// as fio states it, and then the fixture's bytes through the word of the output.
const STAND_IN: &str = r#"#!/bin/bash
dir=$(readlink -f "$0")
dir=${dir%/*}
if [ "$1" = --version ]; then
  echo asked >> "$dir/asked"
  readlink /proc/self/cwd > "$dir/asked.cwd"
  if flock -x -n . true 2> /dev/null; then echo free; else echo held; fi > "$dir/asked.lock"
  if [ -f "$dir/leave" ]; then
    cat "$dir/leave" > left || exit 1
  fi
  if [ -f "$dir/litter" ]; then
    (
      cd "$dir" || exit 1
      setsid sh -c 'echo $$ > "$1" && exec sleep "$2"' sh "$dir/litter.pid" \
        "$(cat "$dir/litter")" < /dev/null > /dev/null 2>&1 &
    )
  fi
  if [ -f "$dir/mute" ]; then
    cd "$dir" || exit 1
    [ -f "$dir/deaf" ] && trap '' TERM
    echo $$ > "$dir/mute.pid"
    exec sleep 600
  fi
  cat "$dir/release" || exit 1
  [ -f "$dir/release-status" ] && exit "$(cat "$dir/release-status")"
  exit 0
fi
out= device=
for arg in "$@"; do
  case $arg in
    --output=*) out=${arg#--output=} ;;
    --filename=*) device=${arg#--filename=} ;;
  esac
done
echo start >> "$dir/starts"
echo "stand-in on standard output"
readlink "/proc/$PPID/exe" > "$dir/parent.exe"
tr '\0' '\n' < "/proc/$PPID/cmdline" > "$dir/parent.words"
readlink "/proc/$PPID/fd/0" > "$dir/parent.stdin"
readlink /proc/self/cwd > "$dir/cwd"
if [ -f "$dir/swap" ]; then
  cp "$dir/swap-workload" "$dir/workload.json" || exit 1
  cp "$dir/swap-targets" "$dir/targets.json" || exit 1
fi
if [ -f "$dir/scribble" ]; then
  echo "no program" > "$dir/tools" || exit 1
fi
if [ -f "$dir/tamper" ]; then
  echo "; a line the fio-job text does not hold" >> cell-job || exit 1
fi
if [ -f "$dir/replace" ]; then
  chmod u+w cell-targets || exit 1
  cat "$dir/replace" > cell-targets || exit 1
fi
if [ -f "$dir/image" ]; then
  sha256sum < "/proc/$PPID/exe" > "$dir/parent.sha256" || exit 1
fi
if [ -f "$dir/plant" ]; then
  echo "another writer's" > cell-record || exit 1
fi
if [ -f "$dir/stall" ]; then
  cd "$dir" || exit 1
  echo $$ > "$dir/stall.pid"
  exec sleep 600
fi
if [ -f "$dir/detach" ]; then
  count=0
  while read -r seconds; do
    count=$((count + 1))
    (
      cd "$dir" || exit 1
      setsid sh -c 'echo $$ > "$1" && exec sleep "$2"' sh "$dir/orphan-$count.pid" "$seconds" \
        < /dev/null > /dev/null 2>&1 &
    )
  done < "$dir/detach"
fi
if [ -x "$dir/swap-behind" ]; then
  state=$PWD
  (
    cd "$dir" || exit 1
    setsid "$dir/swap-behind" "$dir" "$state" < /dev/null > /dev/null 2>&1 &
  )
fi
sed -i "s|^\( *\"filename\" : \)\".*\"|\1\"$device\"|" "$dir/report" || exit 1
cat "$dir/report" > "$out" || exit 1
[ -f "$dir/status" ] && exit "$(cat "$dir/status")"
exit 0
"#;

const SWAP: &str = r#"#!/bin/bash
dir=$1
state=$2
echo $$ > "$dir/swap.pid"
tries=0
while [ ! -f "$state/cell-receipt" ]; do
  tries=$((tries + 1))
  [ "$tries" -gt 1200 ] && exit 1
  sleep 0.05
done
sleep 4
old=$(sha256sum < "$state/cell-samples" | cut -d' ' -f1)
echo >> "$state/cell-samples" || exit 1
new=$(sha256sum < "$state/cell-samples" | cut -d' ' -f1)
sed "s/$old/$new/" "$state/cell-receipt" > "$dir/swap-receipt" || exit 1
cat "$dir/swap-receipt" > "$state/cell-receipt" || exit 1
echo swapped > "$dir/swapped"
"#;

const HOLDER: &str = "exec 9< \"$1\" && flock -x -n 9 && echo held && read -r _";
const LOCKED: &str = "is locked: another run holds it until it ends";
const NEEDED: &str = "the 1 s of the prefill and the 8 s of the workload's timed sections together";
/// The limit of one refusal of the preflight, from the tool's start to its exit.
const PREFLIGHT: Duration = Duration::from_secs(2);
/// The time from which the twin of a timed refusal counts as late: an eighth of [`PREFLIGHT`].
const TWIN_LATE: Duration = Duration::from_millis(250);

fn golden(name: &str) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/measure")
        .join(name);
    fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

#[derive(Debug, PartialEq, Eq)]
enum Shown {
    Gone,
    Leaving,
    Unreaped,
    Running,
}

fn recorded(root: &Path, mark: &str) -> Option<u32> {
    let text = fs::read_to_string(root.join(mark)).ok()?;
    text.trim_end().parse().ok().filter(|id| *id > 1)
}

fn shown(root: &Path, id: u32) -> io::Result<Shown> {
    let stat = match fs::read_to_string(format!("/proc/{id}/stat")) {
        Ok(stat) => stat,
        Err(error)
            if error.kind() == io::ErrorKind::NotFound
                || error.raw_os_error() == Some(libc::ESRCH) =>
        {
            return Ok(Shown::Gone);
        }
        Err(error) => return Err(error),
    };
    let state = stat
        .rsplit(')')
        .next()
        .and_then(|rest| rest.split_ascii_whitespace().next())
        .ok_or_else(|| io::Error::other(format!("/proc/{id}/stat holds no state: {stat}")))?;
    if state == "Z" || state == "X" {
        return Ok(Shown::Unreaped);
    }
    match fs::read_link(format!("/proc/{id}/cwd")) {
        Ok(cwd) if cwd == root => Ok(Shown::Running),
        Ok(_) => Ok(Shown::Gone),
        Err(error)
            if error.kind() == io::ErrorKind::NotFound
                || error.raw_os_error() == Some(libc::ESRCH) =>
        {
            Ok(Shown::Leaving)
        }
        Err(error) => Err(error),
    }
}

fn shown_within(root: &Path, mark: &str, patience: Duration, any_of: &[Shown]) -> bool {
    let id = recorded(root, mark).expect("the stand-in recorded its process");
    let begun = Instant::now();
    loop {
        match shown(root, id).expect("the process's record reads") {
            seen if any_of.contains(&seen) => return true,
            _ if begun.elapsed() >= patience => return false,
            _ => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}

/// `gone_within` holds once the process is reaped. It fits a process that ends while the
/// command lives: the command is a child subreaper, and behind its steps it reaps each child
/// it has until it holds none or its bound passes.
fn gone_within(root: &Path, mark: &str, patience: Duration) -> bool {
    shown_within(root, mark, patience, &[Shown::Gone])
}

/// `ended_within` holds once the process has exited, reaped or not. A process that outlives the
/// command becomes the child of a parent outside it, the command's nearest ancestor subreaper
/// or the init of its PID namespace, and that parent reaps the process at a time of its own.
fn ended_within(root: &Path, mark: &str, patience: Duration) -> bool {
    shown_within(root, mark, patience, &[Shown::Gone, Shown::Unreaped])
}

fn ended(root: &Path, id: u32) -> io::Result<()> {
    let zero: libc::c_long = 0;
    // SAFETY: `pidfd_open` reads its two arguments by value.
    let opened = unsafe {
        libc::syscall(
            libc::SYS_pidfd_open,
            libc::c_long::from(id),
            zero,
            zero,
            zero,
            zero,
            zero,
        )
    };
    let Ok(descriptor) = i32::try_from(opened) else {
        return Err(io::Error::other("pidfd_open returned no descriptor"));
    };
    if descriptor < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `descriptor` is the open descriptor `pidfd_open` returned, and `pinned` alone owns
    // it.
    let pinned = unsafe { OwnedFd::from_raw_fd(descriptor) };
    if shown(root, id)? != Shown::Running {
        return Ok(());
    }
    let (handle, signal) = (
        libc::c_long::from(pinned.as_raw_fd()),
        libc::c_long::from(libc::SIGKILL),
    );
    // SAFETY: `pinned` keeps the process descriptor valid throughout `pidfd_send_signal`.
    let sent = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            handle,
            signal,
            zero,
            zero,
            zero,
            zero,
        )
    };
    match sent {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

struct Cell {
    root: PathBuf,
    variables: Vec<(&'static str, String)>,
}

impl Drop for Cell {
    fn drop(&mut self) {
        for mark in [
            "orphan-1.pid",
            "orphan-2.pid",
            "stall.pid",
            "swap.pid",
            "clone.pid",
            "mute.pid",
            "litter.pid",
        ] {
            if let Some(id) = recorded(&self.root, mark) {
                let _ = ended(&self.root, id);
            }
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Cell {
    fn new() -> Cell {
        let parent = scratch_root()
            .canonicalize()
            .expect("the scratch root resolves");
        let root = make_temp_dir("measure-raw-", &parent).expect("the scratch directory is made");
        let at = |name: &str| root.join(name).to_str().expect("UTF-8").to_owned();
        DirBuilder::new()
            .mode(0o700)
            .create(root.join("state"))
            .expect("the state directory is made");
        fs::write(root.join("workload.json"), golden("workload.json")).expect("the workload");
        let device = File::create_new(root.join("device.img")).expect("the device is made");
        device.set_len(SPAN).expect("the device is sized");
        crate::stand_in::executable(&root.join("fio"), STAND_IN);
        fs::write(root.join("release"), "fio-3.32\n").expect("the release is written");
        fs::write(root.join("report"), golden("fio.json")).expect("the report is written");
        let limit = (RESERVE_S + 235).to_string();
        let variables = vec![
            ("KESTRIKE_CELL_RUN", "noise-01".to_owned()),
            ("KESTRIKE_CELL_CLASS", "noise".to_owned()),
            ("KESTRIKE_CELL_COMMIT", COMMIT.to_owned()),
            ("KESTRIKE_CELL_DEVICE", at("device.img")),
            ("KESTRIKE_CELL_BYTES", SPAN.to_string()),
            ("KESTRIKE_CELL_STATE", at("state")),
            ("KESTRIKE_CELL_LIMIT_S", limit),
            ("KESTRIKE_CELL_WORKLOAD", at("workload.json")),
            ("KESTRIKE_CELL_FIO", at("fio")),
            ("KESTRIKE_CELL_TOOLS", BINARY.to_owned()),
        ];
        Cell { root, variables }
    }

    fn at(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    fn path(&self, name: &str) -> String {
        self.at(name).to_str().expect("UTF-8").to_owned()
    }

    fn set(&mut self, name: &'static str, value: &str) {
        self.variables.retain(|(known, _)| *known != name);
        self.variables.push((name, value.to_owned()));
    }

    fn unset(&mut self, name: &str) {
        self.variables.retain(|(known, _)| *known != name);
    }

    fn mark(&self, name: &str) {
        fs::write(self.at(name), "").expect("the mark is written");
    }

    fn candidate(&mut self, targets: &str) {
        fs::write(self.at("targets.json"), targets).expect("the targets are written");
        self.set("KESTRIKE_CELL_CLASS", "candidate");
        let path = self.path("targets.json");
        self.set("KESTRIKE_CELL_TARGETS", &path);
    }

    fn command(&self, args: &[&str]) -> Command {
        self.under(BINARY, &[], args)
    }

    fn under(&self, program: &str, first: &[&str], args: &[&str]) -> Command {
        let mut command = Command::new(program);
        command
            .args(first)
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
            .arg("measure-raw")
            .args(args)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .envs(self.variables.iter().map(|(name, value)| (name, value)));
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        crate::restart::bounded(self.command(args), Duration::from_secs(240))
    }

    fn started(&self, input: Stdio, output: Stdio) -> Child {
        self.started_with(input, output, Stdio::piped())
    }

    fn started_with(&self, input: Stdio, output: Stdio, error: Stdio) -> Child {
        self.command(&[])
            .process_group(0)
            .stdin(input)
            .stdout(output)
            .stderr(error)
            .spawn()
            .expect("the tool starts")
    }

    fn waited_for(&self, name: &str) {
        waited_until(&format!("{name} did not appear"), || self.at(name).exists());
    }

    fn state(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.at("state"))
            .expect("the state directory lists")
            .map(|entry| entry.expect("an entry reads").file_name())
            .map(|name| name.into_string().expect("UTF-8"))
            .collect();
        names.sort();
        names
    }

    fn started_fio(&self) -> bool {
        self.at("starts").exists()
    }

    fn version_starts(&self) -> usize {
        match fs::read_to_string(self.at("asked")) {
            Ok(marks) => marks.lines().count(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => 0,
            Err(error) => panic!("the stand-in's marks do not read: {error}"),
        }
    }

    fn device_length_blocks_and_last_write(&self) -> (u64, u64, std::time::SystemTime) {
        let meta = fs::metadata(self.at("device.img")).expect("the device's status reads");
        let written = meta.modified().expect("the device's last write reads");
        (meta.len(), meta.blocks(), written)
    }

    fn record(&self) -> Vec<(String, Value)> {
        let path = self.at("state/cell-record");
        let meta = fs::symlink_metadata(&path).expect("the record's status reads");
        assert!(meta.is_file());
        assert_eq!(meta.mode() & 0o7777, 0o600);
        let text = fs::read_to_string(&path).expect("the record reads");
        let line = text
            .strip_suffix('\n')
            .expect("the record ends in a line feed");
        assert!(!line.contains('\n'), "{text}");
        let Ok(Value::Object(members)) = parse(line.as_bytes()) else {
            panic!("the record is no JSON object: {text}");
        };
        let names: Vec<&str> = members.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, MEMBERS);
        members
    }

    fn copy(&self, name: &str) -> Vec<u8> {
        let path = self.at("state").join(name);
        let meta = fs::symlink_metadata(&path).expect("the copy's status reads");
        assert!(meta.is_file(), "{name}");
        assert_eq!(meta.mode() & 0o7777, 0o400, "{name}");
        fs::read(&path).expect("the copy reads")
    }
}

fn stderr(run: &Output) -> String {
    String::from_utf8_lossy(&run.stderr).into_owned()
}

fn member<'v>(members: &'v [(String, Value)], key: &str) -> &'v Value {
    let found = members.iter().find(|(name, _)| name == key);
    &found
        .unwrap_or_else(|| panic!("the record holds no {key}"))
        .1
}

fn text(value: &str) -> Value {
    Value::Text(value.to_owned())
}

fn digest(bytes: &[u8]) -> Value {
    text(&hexdigest(bytes))
}

fn refused(cell: &Cell, run: &Output, reason: &str) -> Vec<(String, Value)> {
    assert_eq!(run.status.code(), Some(1), "{reason}: {}", stderr(run));
    assert!(run.stdout.is_empty(), "{reason}");
    assert!(stderr(run).contains(reason), "{reason}: {}", stderr(run));
    let record = cell.record();
    assert_eq!(*member(&record, "exit"), Value::Integer(1));
    assert_eq!(*member(&record, "measures"), Value::Integer(0));
    assert_eq!(*member(&record, "run"), text("noise-01"));
    assert_eq!(
        *member(&record, "tools_sha256"),
        digest(&fs::read(BINARY).expect("the tools read"))
    );
    assert_eq!(
        *member(&record, "workload_sha256"),
        digest(&golden("workload.json"))
    );
    record
}

fn nulls(record: &[(String, Value)], keys: &[&str]) {
    for key in keys {
        assert_eq!(*member(record, key), Value::Null, "{key}");
    }
}

fn kept(names: &[&str]) -> String {
    let lines = String::from_utf8(golden("raw-measures.txt")).expect("UTF-8");
    lines
        .split_inclusive('\n')
        .filter(|line| names.iter().any(|name| line.contains(name)))
        .collect()
}

fn targets(names: &[&str]) -> String {
    let ids: Vec<String> = names
        .iter()
        .map(|name| format!("{{\"id\": \"made.{name}\"}}"))
        .collect();
    format!("{{\"kind\": \"made\", \"targets\": [{}]}}", ids.join(", "))
}

fn status_flags(file: &File, flags: libc::c_int) {
    // SAFETY: `fcntl` with `F_SETFL` takes a descriptor and a flag word by value.
    let set = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETFL, flags) };
    assert_eq!(set, 0, "the flags are set");
}

fn full_pipe() -> (File, OwnedFd) {
    let (reader, writer) = io::pipe().expect("a pipe opens");
    let mut writer = File::from(OwnedFd::from(writer));
    status_flags(&writer, libc::O_WRONLY | libc::O_NONBLOCK);
    loop {
        match writer.write(&[b'x'; 4096]) {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
            Err(error) => panic!("the pipe is not filled: {error}"),
        }
    }
    status_flags(&writer, libc::O_WRONLY);
    (File::from(OwnedFd::from(reader)), OwnedFd::from(writer))
}

fn waited_until(unmet: &str, holds: impl Fn() -> bool) {
    let begun = Instant::now();
    while !holds() {
        assert!(begun.elapsed() < Duration::from_secs(120), "{unmet}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn writing(child: &Child) -> bool {
    let held = PathBuf::from(format!("/proc/{}/fd", child.id()));
    let output = fs::read_link(held.join("1")).expect("the command's standard output reads");
    let mut entries = fs::read_dir(&held).expect("the command's descriptors list");
    entries.any(|entry| {
        let name = entry.expect("a descriptor's entry reads").file_name();
        name != "1" && fs::read_link(held.join(name)).is_ok_and(|link| link == output)
    })
}

fn signalled(child: &Child) {
    let id = libc::pid_t::try_from(child.id()).expect("a process id fits");
    assert!(id > 1);
    // SAFETY: Targeting the child alone requires `id` to be positive and still identify that
    // child when `kill` runs.
    let sent = unsafe { libc::kill(id, libc::SIGTERM) };
    assert_eq!(
        sent, 0,
        "the case signals the command it started and holds unreaped"
    );
}

/// `Opens` detects opens of the watched path. Inotify can coalesce identical unread events.
struct Opens(File);

impl Opens {
    fn of(path: &Path) -> Opens {
        // SAFETY: `inotify_init1` takes its flags by value.
        let queue = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        let unmade = io::Error::last_os_error();
        assert!(queue >= 0, "no watch queue opens: {unmade}");
        // SAFETY: `queue` is the open descriptor `inotify_init1` returned, and the file alone
        // owns it.
        let queue = File::from(unsafe { OwnedFd::from_raw_fd(queue) });
        let name = CString::new(path.as_os_str().as_bytes()).expect("a path with no NUL");
        // SAFETY: `name` is a NUL-terminated string this function owns until the call returns.
        let watch =
            unsafe { libc::inotify_add_watch(queue.as_raw_fd(), name.as_ptr(), libc::IN_OPEN) };
        let unwatched = io::Error::last_os_error();
        assert!(watch >= 0, "{path:?} takes no watch: {unwatched}");
        Opens(queue)
    }

    /// `seen` drains the queue and returns `true` if it read any events.
    fn seen(&self) -> bool {
        let (mut events, mut any) = ([0_u8; 4096], false);
        loop {
            match (&self.0).read(&mut events) {
                Ok(_) => any = true,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return any,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => panic!("the watch's queue does not read: {error}"),
            }
        }
    }
}

/// `holder` returns a child process that holds the exclusive lock of the cell's state
/// directory.
fn holder(cell: &Cell) -> Child {
    let mut holder = Command::new("sh")
        .args(["-c", HOLDER, "sh"])
        .arg(cell.at("state"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("the holder starts");
    let said = holder.stdout.take().expect("the holder's standard output");
    let mut line = String::new();
    let read = BufReader::new(said).read_line(&mut line);
    assert_eq!(
        (read.ok(), line.as_str()),
        (Some(5), "held\n"),
        "the holder takes the lock and says so"
    );
    holder
}

fn unheld(mut holder: Child) {
    holder.kill().expect("the case ends the holder");
    let ended = holder.wait().expect("the holder's end reads");
    assert_eq!(
        std::os::unix::process::ExitStatusExt::signal(&ended),
        Some(libc::SIGKILL),
        "the holder held the lock until the case ended it: {ended}"
    );
}

/// `too_few_seconds` returns `true` if `reasons` names fewer than `NEED_S` seconds left for
/// fio-run or reports that the admission or one of its calls missed its deadline.
fn too_few_seconds(reasons: &str) -> bool {
    let fewer = |head: &str, tail: &str| {
        reasons.split(head).skip(1).any(|rest| {
            let seconds = rest.split_once(tail).map(|(seconds, _)| seconds.parse());
            matches!(seconds, Some(Ok(seconds)) if u64::lt(&seconds, &NEED_S))
        })
    };
    let unstarted = "measure-raw: fio-run is not started: ";
    fewer(
        " leaves fio-run ",
        &format!(" s at the admission's end, below {NEEDED}"),
    ) || fewer(
        unstarted,
        &format!(" s of the limit are left for it at its start, below {NEEDED}"),
    ) || [
        &format!("{unstarted}no second of the limit is left for it at its start"),
        "measure-raw: the admission did not return by the bound the command holds it to",
        "the command left the call at its bound, ahead of the call's next step",
    ]
    .iter()
    .any(|bound| reasons.contains(*bound))
}

fn started_under_a_short_limit(
    made: impl Fn() -> Cell,
    run: impl Fn(&Cell) -> Output,
    said: bool,
) -> (Cell, Output) {
    let mut margin = 4;
    loop {
        let mut cell = made();
        let limit = RESERVE_S + NEED_S + margin;
        cell.set("KESTRIKE_CELL_LIMIT_S", &limit.to_string());
        let begun = Instant::now();
        let output = run(&cell);
        if cell.started_fio() {
            return (cell, output);
        }
        let used = begun.elapsed().as_secs() + 1;
        let reasons = stderr(&output);
        assert_eq!(output.status.code(), Some(1), "{reasons}");
        assert!(
            !said || too_few_seconds(&reasons),
            "the run started no fio for another reason than the seconds left: {reasons}"
        );
        assert!(
            margin < MARGIN_MAX_S,
            "a limit of {limit} s left fio-run too few seconds: the run took {used} s ahead \
             of it: {reasons}"
        );
        margin = (2 * used + 4).max(2 * margin).min(MARGIN_MAX_S);
    }
}

#[test]
fn a_run_over_a_regular_file_leaves_its_files_and_prints_the_judge_s_lines() {
    let mut cell = Cell::new();
    let mut image = fs::read(BINARY).expect("the tools read");
    image.extend_from_slice(b"\nbytes behind the program that mark this copy\n");
    fs::write(cell.at("tools"), &image).expect("the tools are copied");
    fs::set_permissions(cell.at("tools"), Permissions::from_mode(0o500)).expect("the mode is set");
    let tools = cell.path("tools");
    cell.set("KESTRIKE_CELL_TOOLS", &tools);
    let input = File::open(cell.at("workload.json")).expect("a file for standard input");
    cell.mark("image");
    let child = cell.started(Stdio::from(input), Stdio::piped());
    let run = crate::restart::bounded_started(child, Duration::from_secs(240));
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    assert_eq!(run.stdout, golden("raw-measures.txt"));
    let read = |name: &str| fs::read_to_string(cell.at(name)).expect("the stand-in's note reads");
    assert_eq!(read("parent.exe").trim_end(), "/memfd:raw-tools (deleted)");
    assert_eq!(
        read("parent.sha256").split_whitespace().next(),
        Some(hexdigest(&image).as_str()),
        "fio's parent runs the bytes the record names"
    );
    assert_eq!(read("parent.stdin").trim_end(), "/dev/null");
    assert_eq!(read("cwd").trim_end(), cell.path("state"));
    assert_eq!(
        read("asked.cwd").trim_end(),
        cell.path("state"),
        "the fio that states its release runs in the state directory, as fio-run's fio does"
    );
    assert_eq!(
        read("asked.lock"),
        "held\n",
        "the command holds the state directory's lock while fio states its release"
    );
    let words = read("parent.words");
    for word in [
        "fio-run",
        "./cell-workload",
        "./cell-job",
        "./cell-samples",
        "./cell-receipt",
    ] {
        assert_eq!(
            words.lines().filter(|line| *line == word).count(),
            1,
            "{word}: {words}"
        );
    }
    assert!(!words.contains(&cell.path("workload.json")), "{words}");
    let said = stderr(&run);
    assert!(said.contains("stand-in on standard output\n"), "{said}");
    assert!(
        !said.contains("diagnostic"),
        "the judge read the receipt: {said}"
    );
    assert_eq!(cell.state(), FILES);
    let report = fs::read(cell.at("report")).expect("the report reads");
    assert_eq!(
        fs::read(cell.at("state/cell-samples")).expect("the samples read"),
        report
    );
    assert_eq!(
        fs::read(cell.at("state/cell-job")).expect("the job reads"),
        golden("job.fio")
    );
    assert_eq!(cell.copy("cell-workload"), golden("workload.json"));
    let receipt = fs::read(cell.at("state/cell-receipt")).expect("the receipt reads");
    let receipt = parse(receipt.strip_suffix(b"\n").expect("a line")).expect("the receipt parses");
    let record = cell.record();
    assert_ne!(
        hexdigest(&image),
        hexdigest(&fs::read(BINARY).expect("the tools read"))
    );
    for (key, value) in [
        ("form", Value::Integer(1)),
        ("run", text("noise-01")),
        ("kind", text("made")),
        ("class", text("noise")),
        ("commit", text(COMMIT)),
        ("tools_sha256", digest(&image)),
        ("workload_sha256", digest(&golden("workload.json"))),
        ("targets_sha256", Value::Null),
        ("samples_sha256", digest(&report)),
        ("fio_version", text("fio-3.32")),
        ("measures", Value::Integer(7)),
        ("exit", Value::Integer(0)),
    ] {
        assert_eq!(*member(&record, key), value, "{key}");
    }
    let Value::Object(bound) = &receipt else {
        panic!("the receipt is no object");
    };
    for key in RECEIPT_MEMBERS {
        assert_eq!(member(&record, key), member(bound, key), "{key}");
    }
    assert_eq!(*member(bound, "status"), Value::Integer(0));
    assert_eq!(*member(bound, "output_sha256"), digest(&report));
    assert_eq!(read("starts"), "start\n");
}

#[test]
fn a_candidate_run_prints_the_lines_its_targets_file_names() {
    let mut cell = Cell::new();
    let named = ["raw-read-p50", "raw-write-rate"];
    cell.candidate(&targets(&named));
    let run = cell.run(&[]);
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    assert_eq!(String::from_utf8_lossy(&run.stdout), kept(&named));
    let record = cell.record();
    assert_eq!(*member(&record, "class"), text("candidate"));
    assert_eq!(*member(&record, "measures"), Value::Integer(2));
    assert_eq!(
        *member(&record, "targets_sha256"),
        digest(targets(&named).as_bytes())
    );
    let mut files = FILES.to_vec();
    files.insert(4, "cell-targets");
    assert_eq!(cell.state(), files);
    assert_eq!(cell.copy("cell-targets"), targets(&named).as_bytes());
}

#[test]
fn a_candidate_whose_targets_file_names_no_raw_target_is_refused_ahead_of_fio_with_no_file() {
    let rows = [
        ("a file of no target", targets(&[])),
        (
            "a file of cache targets alone",
            targets(&["hit-latency-p50", "hit-throughput"]),
        ),
    ];
    for (row, file) in rows {
        let mut cell = Cell::new();
        cell.candidate(&file);
        let run = cell.run(&[]);
        assert_eq!(run.status.code(), Some(1), "{row}: {}", stderr(&run));
        let reason = "targets.json\": the targets file names no raw target of the kind \"made\"";
        assert!(stderr(&run).contains(reason), "{row}: {}", stderr(&run));
        assert!(run.stdout.is_empty(), "{row}");
        assert!(cell.state().is_empty(), "{row}: {:?}", cell.state());
        assert!(!cell.started_fio(), "{row}: fio started");
    }
    let mut cell = Cell::new();
    cell.candidate(&targets(&["hit-latency-p50", "raw-read-p99"]));
    let run = cell.run(&[]);
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        kept(&["raw-read-p99"]),
        "a file that names one raw target beside a cache target gives that target's line"
    );
    assert_eq!(*member(&cell.record(), "measures"), Value::Integer(1));
}

/// The mask alone decides the modes: the case clears the default ACL of its two directories,
/// which would take the mask's place. The command keeps the mask's six other bits, so mode
/// 0644 stays whole under a mask of the owner's write bit alone.
#[test]
fn a_run_under_a_mask_that_clears_the_owner_s_bits_leaves_fio_run_s_files_to_their_owner() {
    for (mask, mode) in [("0777", 0o600), ("0200", 0o644)] {
        let cell = Cell::new();
        for directory in [cell.at(""), cell.at("state")] {
            crate::pre_push_checks::row_place::clear_default_list(&directory);
        }
        let masked = format!("umask {mask} && exec \"$@\"");
        let child = cell
            .under("sh", &["-c", &masked, "sh", BINARY], &[])
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the shell starts");
        let run = crate::restart::bounded_started(child, Duration::from_secs(240));
        for name in ["cell-job", "cell-samples", "cell-receipt"] {
            let meta = fs::symlink_metadata(cell.at("state").join(name));
            let meta = meta.unwrap_or_else(|error| panic!("{mask} {name}: {error}"));
            assert_eq!(
                meta.mode() & 0o7777,
                mode,
                "{mask} {name}: mode 0644 less the bits of the mask that are no owner's bit"
            );
        }
        assert_eq!(run.status.code(), Some(0), "{mask}: {}", stderr(&run));
        assert_eq!(run.stdout, golden("raw-measures.txt"), "{mask}");
        assert_eq!(cell.state(), FILES, "{mask}");
        let record = cell.record();
        assert_eq!(*member(&record, "exit"), Value::Integer(0), "{mask}");
        assert_eq!(*member(&record, "measures"), Value::Integer(7), "{mask}");
    }
}

#[test]
fn both_steps_read_the_admitted_copies_whatever_the_given_files_then_hold() {
    let mut cell = Cell::new();
    let named = ["raw-read-p50", "raw-write-rate"];
    cell.candidate(&targets(&named));
    fs::copy(BINARY, cell.at("tools")).expect("the tools are copied");
    fs::set_permissions(cell.at("tools"), Permissions::from_mode(0o700)).expect("the mode is set");
    let tools = cell.path("tools");
    cell.set("KESTRIKE_CELL_TOOLS", &tools);
    let workload = String::from_utf8(golden("workload.json")).expect("UTF-8");
    assert_eq!(workload.matches("\"steady_s\": 2").count(), 1);
    let other = workload.replacen("\"steady_s\": 2", "\"steady_s\": 3", 1);
    fs::write(cell.at("swap-workload"), &other).expect("the other workload is written");
    fs::write(cell.at("swap-targets"), targets(&["raw-read-p99"])).expect("the other targets");
    cell.mark("swap");
    cell.mark("scribble");
    let run = cell.run(&[]);
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    assert_eq!(
        fs::read(cell.at("workload.json")).expect("the given workload reads"),
        other.as_bytes(),
        "the stand-in replaced the given workload"
    );
    assert_eq!(
        fs::read(cell.at("tools")).expect("the given tools read"),
        b"no program\n",
        "the stand-in wrote over the given tools"
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout), kept(&named));
    let record = cell.record();
    for (key, value) in [
        ("workload_sha256", digest(&golden("workload.json"))),
        ("targets_sha256", digest(targets(&named).as_bytes())),
        (
            "tools_sha256",
            digest(&fs::read(BINARY).expect("the tools read")),
        ),
        ("measures", Value::Integer(2)),
        ("exit", Value::Integer(0)),
    ] {
        assert_eq!(*member(&record, key), value, "{key}");
    }
    assert_eq!(cell.copy("cell-workload"), golden("workload.json"));
    assert_eq!(cell.copy("cell-targets"), targets(&named).as_bytes());
}

#[test]
fn each_refusal_ahead_of_fio_names_its_reason_and_writes_no_file() {
    type Change = fn(&mut Cell);
    let rows: [(&str, Change, i32, &str); 28] = [
        (
            "a workload path that names a FIFO",
            |cell| {
                fs::remove_file(cell.at("workload.json")).unwrap();
                let made = Command::new("mkfifo")
                    .arg(cell.at("workload.json"))
                    .status();
                assert!(made.unwrap().success());
            },
            1,
            "workload.json\": the file is no regular file",
        ),
        (
            "a byte count above the span",
            |cell| cell.set("KESTRIKE_CELL_BYTES", &(SPAN + 4096).to_string()),
            1,
            "KESTRIKE_CELL_BYTES is 1073745920 and the span of",
        ),
        (
            "a byte count below the span",
            |cell| cell.set("KESTRIKE_CELL_BYTES", &(SPAN - 4096).to_string()),
            1,
            "fio's prefill writes the whole span",
        ),
        (
            "a missing workload file",
            |cell| fs::remove_file(cell.at("workload.json")).unwrap(),
            1,
            "workload.json\": ",
        ),
        (
            "a workload that is a directory",
            |cell| {
                fs::remove_file(cell.at("workload.json")).unwrap();
                fs::create_dir(cell.at("workload.json")).unwrap();
            },
            1,
            "workload.json\": ",
        ),
        (
            "a workload of another form",
            |cell| fs::write(cell.at("workload.json"), "{\"kind\": \"made\"}\n").unwrap(),
            1,
            "workload.json\": ",
        ),
        (
            "a workload whose split gives a class no share of fio's requests",
            |cell| {
                let workload = String::from_utf8(golden("workload.json")).unwrap();
                assert_eq!(workload.matches("\"weights\": [0, 1]").count(), 1);
                let unfit = workload.replacen("\"weights\": [0, 1]", "\"weights\": [1, 1000]", 1);
                fs::write(cell.at("workload.json"), unfit).unwrap();
            },
            1,
            "workload.json\": ",
        ),
        (
            "a missing fio",
            |cell| fs::remove_file(cell.at("fio")).unwrap(),
            1,
            "KESTRIKE_CELL_FIO",
        ),
        (
            "a fio that is no executable",
            |cell| fs::set_permissions(cell.at("fio"), Permissions::from_mode(0o644)).unwrap(),
            1,
            "is no executable regular file",
        ),
        (
            "a missing device",
            |cell| fs::remove_file(cell.at("device.img")).unwrap(),
            1,
            "KESTRIKE_CELL_DEVICE",
        ),
        (
            "a device that is a directory",
            |cell| {
                fs::remove_file(cell.at("device.img")).unwrap();
                fs::create_dir(cell.at("device.img")).unwrap();
            },
            1,
            "names neither a block device nor a regular file",
        ),
        (
            "a tools file that is no executable",
            |cell| {
                fs::write(cell.at("tools"), "no program\n").unwrap();
                fs::set_permissions(cell.at("tools"), Permissions::from_mode(0o400)).unwrap();
                let tools = cell.path("tools");
                cell.set("KESTRIKE_CELL_TOOLS", &tools);
            },
            1,
            "is no executable file",
        ),
        (
            "a missing tools binary",
            |cell| {
                let absent = cell.path("absent");
                cell.set("KESTRIKE_CELL_TOOLS", &absent);
            },
            1,
            "KESTRIKE_CELL_TOOLS",
        ),
        (
            "a tools path that is a directory",
            |cell| {
                fs::create_dir(cell.at("tools")).unwrap();
                let tools = cell.path("tools");
                cell.set("KESTRIKE_CELL_TOOLS", &tools);
            },
            1,
            "is no regular file of at most 1073741824 bytes",
        ),
        (
            "a candidate whose targets file is missing",
            |cell| {
                cell.candidate("{}");
                fs::remove_file(cell.at("targets.json")).unwrap();
            },
            1,
            "targets.json\": ",
        ),
        (
            "a candidate whose targets file is of another kind",
            |cell| cell.candidate("{\"kind\": \"other\", \"targets\": []}"),
            1,
            "targets.json\": ",
        ),
        (
            "a missing state directory",
            |cell| fs::remove_dir(cell.at("state")).unwrap(),
            1,
            "the state directory",
        ),
        (
            "a state directory that holds an entry",
            |cell| fs::write(cell.at("state/cell-record"), "an earlier run's\n").unwrap(),
            1,
            "holds \"cell-record\": a raw measure starts in an empty state directory",
        ),
        (
            "a state directory its group can write",
            |cell| fs::set_permissions(cell.at("state"), Permissions::from_mode(0o770)).unwrap(),
            1,
            ": it must be a directory of user ",
        ),
        (
            "a state path that ends in a slash",
            |cell| {
                let spelled = format!("{}/", cell.path("state"));
                cell.set("KESTRIKE_CELL_STATE", &spelled);
            },
            1,
            "ends in no name of its own",
        ),
        (
            "a workload file behind a link at its last name",
            |cell| {
                fs::rename(cell.at("workload.json"), cell.at("real.json")).unwrap();
                symlink(cell.at("real.json"), cell.at("workload.json")).unwrap();
            },
            1,
            "workload.json\": ",
        ),
        (
            "a fio that is a directory",
            |cell| {
                fs::remove_file(cell.at("fio")).unwrap();
                fs::create_dir(cell.at("fio")).unwrap();
            },
            1,
            "is no executable regular file",
        ),
        (
            "a link at the state path",
            |cell| {
                fs::rename(cell.at("state"), cell.at("real")).unwrap();
                symlink(cell.at("real"), cell.at("state")).unwrap();
            },
            1,
            "measure-raw: the state directory",
        ),
        (
            "an unset variable",
            |cell| cell.unset("KESTRIKE_CELL_LIMIT_S"),
            2,
            "measure-raw: KESTRIKE_CELL_LIMIT_S is unset\nusage: measure-raw\n       measure-raw --help\n",
        ),
        (
            "a limit of the reserve alone",
            |cell| cell.set("KESTRIKE_CELL_LIMIT_S", &RESERVE_S.to_string()),
            1,
            "KESTRIKE_CELL_LIMIT_S of 365 leaves fio no second",
        ),
        (
            "a limit of the reserve and the timed sections alone",
            |cell| cell.set("KESTRIKE_CELL_LIMIT_S", &(RESERVE_S + TIMED_S).to_string()),
            1,
            "KESTRIKE_CELL_LIMIT_S of 373 is not above 374, the sum of 365, the 1 s of the \
             prefill and the 8 s of the workload's timed sections",
        ),
        (
            "a limit one second below the least value of its bound",
            |cell| cell.set("KESTRIKE_CELL_LIMIT_S", &(RESERVE_S + NEED_S).to_string()),
            1,
            "KESTRIKE_CELL_LIMIT_S of 374 is not above 374, the sum of 365, the 1 s of the \
             prefill and the 8 s of the workload's timed sections",
        ),
        (
            "a limit with a leading zero that leaves fio no second",
            |cell| cell.set("KESTRIKE_CELL_LIMIT_S", "0365"),
            1,
            "KESTRIKE_CELL_LIMIT_S of 365 leaves fio no second",
        ),
    ];
    for (row, change, code, reason) in rows {
        let mut cell = Cell::new();
        change(&mut cell);
        let listed = |cell: &Cell| fs::read_dir(cell.at("state")).map(|_| cell.state()).ok();
        let before = listed(&cell);
        let run = cell.run(&[]);
        assert_eq!(run.status.code(), Some(code), "{row}: {}", stderr(&run));
        assert!(run.stdout.is_empty(), "{row}");
        assert!(stderr(&run).contains(reason), "{row}: {}", stderr(&run));
        assert!(!cell.started_fio(), "{row}: fio started");
        let asked = usize::from(row.contains(" tools "));
        assert_eq!(
            cell.version_starts(),
            asked,
            "{row}: the tools binary alone is read behind fio's release"
        );
        assert_eq!(listed(&cell), before, "{row}");
        if row == "a state directory that holds an entry" {
            let kept = fs::read(cell.at("state/cell-record")).expect("the entry reads");
            assert_eq!(kept, b"an earlier run's\n");
        }
    }
    let cell = Cell::new();
    let run = cell.run(&["--help", "--help"]);
    assert_eq!(run.status.code(), Some(2), "{}", stderr(&run));
    let fault = "measure-raw: the command takes no argument\nusage: measure-raw --help\n";
    assert_eq!(stderr(&run), fault);
    assert!(run.stdout.is_empty() && cell.state().is_empty() && !cell.started_fio());
    let run = cell.run(&["--help"]);
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    assert_eq!(stderr(&run), "");
    let text = String::from_utf8(run.stdout).expect("UTF-8");
    let opening = "usage: measure-raw\n       measure-raw --help\nOne raw-mode measure of a cell";
    assert!(text.starts_with(opening), "{text}");
    let closing = "The command makes no cell-unstopped and no bind.lock.\n";
    assert!(text.ends_with(closing), "{text}");
    assert!(cell.state().is_empty() && !cell.started_fio());
}

#[test]
fn a_state_directory_another_run_holds_is_refused_ahead_of_the_device_s_open_and_of_fio() {
    let cell = Cell::new();
    let device = cell.at("device.img");
    fs::set_permissions(&device, Permissions::from_mode(0o400)).expect("the mode is set");
    let before = cell.device_length_blocks_and_last_write();
    let opens = Opens::of(&device);
    let holder = holder(&cell);
    let run = cell.run(&[]);
    assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
    assert_eq!(
        stderr(&run),
        format!(
            "measure-raw: the state directory {:?} {LOCKED}\n",
            cell.path("state")
        ),
        "the lock's refusal stands ahead of the refusal of a device that does not open"
    );
    assert!(run.stdout.is_empty() && cell.state().is_empty() && !cell.started_fio());
    assert_eq!(
        cell.version_starts(),
        0,
        "fio stated its release for a run the lock refuses"
    );
    assert!(
        !opens.seen(),
        "the device was opened for a run the lock refuses"
    );
    assert_eq!(cell.device_length_blocks_and_last_write(), before);
    unheld(holder);
    fs::set_permissions(&device, Permissions::from_mode(0o600)).expect("the mode is set");
    let run = cell.run(&[]);
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    assert!(
        opens.seen(),
        "the watch reads the device's open by a run that the lock admits"
    );
}

#[test]
fn a_fio_of_another_release_is_refused_ahead_of_any_write_with_both_releases() {
    let rows = [
        ("a later release", "fio-3.36\n", "\"fio-3.36\\n\""),
        ("the release with no line feed", "fio-3.32", "\"fio-3.32\""),
        ("no answer", "", "\"\""),
    ];
    for (row, release, shown) in rows {
        let cell = Cell::new();
        fs::write(cell.at("release"), release).expect("the release is written");
        let before = cell.device_length_blocks_and_last_write();
        let run = cell.run(&[]);
        assert_eq!(run.status.code(), Some(1), "{row}: {}", stderr(&run));
        assert_eq!(
            stderr(&run),
            format!(
                "measure-raw: KESTRIKE_CELL_FIO {:?} answers --version with {shown}, and the \
                 judge takes the fio that answers with the one line \"fio-3.32\"\n",
                cell.path("fio")
            ),
            "{row}"
        );
        assert!(run.stdout.is_empty() && cell.state().is_empty(), "{row}");
        assert!(!cell.started_fio(), "{row}: fio started for a run");
        assert_eq!(cell.version_starts(), 1, "{row}");
        assert_eq!(cell.device_length_blocks_and_last_write(), before, "{row}");
        let note = |name: &str| fs::read_to_string(cell.at(name)).expect("the note reads");
        assert_eq!(note("asked.cwd").trim_end(), cell.path("state"), "{row}");
        assert_eq!(
            note("asked.lock"),
            "held\n",
            "{row}: fio stated its release under the state directory's lock"
        );
        unheld(holder(&cell));
    }
}

#[test]
fn a_fio_whose_release_does_not_read_is_refused_ahead_of_any_write() {
    let cell = Cell::new();
    fs::write(cell.at("release-status"), "3\n").expect("the status is written");
    let before = cell.device_length_blocks_and_last_write();
    let run = cell.run(&[]);
    assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
    assert_eq!(
        stderr(&run),
        format!(
            "measure-raw: KESTRIKE_CELL_FIO {:?}: the fio that states its release ended with \
             exit status: 3\n",
            cell.path("fio")
        )
    );
    assert!(run.stdout.is_empty() && cell.state().is_empty() && !cell.started_fio());
    assert_eq!(cell.device_length_blocks_and_last_write(), before);

    let cell = Cell::new();
    cell.mark("mute");
    let run = cell.run(&[]);
    assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
    assert_eq!(
        stderr(&run),
        format!(
            "measure-raw: KESTRIKE_CELL_FIO {:?}: the fio that states its release passed the \
             bound the command holds it to; it ended behind SIGTERM\n",
            cell.path("fio")
        )
    );
    assert!(run.stdout.is_empty() && cell.state().is_empty() && !cell.started_fio());
    assert_eq!(cell.version_starts(), 1);
    assert!(
        ended_within(&cell.root, "mute.pid", Duration::from_secs(10)),
        "the fio that gave no release still runs"
    );
}

fn exited(child: &mut Child) -> std::process::ExitStatus {
    let begun = Instant::now();
    loop {
        if let Some(status) = child.try_wait().expect("the command's exit reads") {
            return status;
        }
        assert!(
            begun.elapsed() < Duration::from_secs(120),
            "the command still runs"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_command_that_leaves_its_admission_exits_behind_the_end_of_the_fio_that_states_its_release() {
    let rows: [(&str, Option<u64>, &str); 2] = [
        (
            "a signal to the command alone",
            None,
            "measure-raw: the admission did not return ahead of a recorded signal; signal 15 \
             arrived while the fio that states its release ran; it ended behind the command's \
             SIGKILL\n",
        ),
        (
            "the admission's bound",
            Some(RESERVE_S + NEED_S + 1),
            "measure-raw: the admission did not return by the bound the command holds it to, \
             and the command left the call running; the fio that states its release passed the \
             bound the command holds it to; it ended behind the command's SIGKILL\n",
        ),
    ];
    for (row, limit, reason) in rows {
        let mut cell = Cell::new();
        cell.mark("mute");
        cell.mark("deaf");
        if let Some(limit) = limit {
            cell.set("KESTRIKE_CELL_LIMIT_S", &limit.to_string());
        }
        let mut child = cell.started(Stdio::null(), Stdio::piped());
        cell.waited_for("mute.pid");
        let id = recorded(&cell.root, "mute.pid").expect("the stand-in recorded its process");
        if limit.is_none() {
            signalled(&child);
        }
        let status = exited(&mut child);
        assert_eq!(
            shown(&cell.root, id).expect("the process's record reads"),
            Shown::Gone,
            "{row}: the fio that ignores SIGTERM is reaped ahead of the command's exit"
        );
        assert_eq!(status.code(), Some(1), "{row}");
        let mut said = String::new();
        let mut errors = child.stderr.take().expect("the command's standard error");
        errors
            .read_to_string(&mut said)
            .expect("the command's standard error reads");
        assert_eq!(said, reason, "{row}");
        assert!(cell.state().is_empty() && !cell.started_fio(), "{row}");
        assert_eq!(cell.version_starts(), 1, "{row}");
    }
}

#[test]
fn a_process_the_fio_that_states_its_release_leaves_is_waited_for_by_a_run_alone() {
    let cell = Cell::new();
    fs::write(cell.at("litter"), "4\n").expect("the mark is written");
    let run = cell.run(&[]);
    let id = recorded(&cell.root, "litter.pid").expect("the left process recorded itself");
    assert_eq!(
        shown(&cell.root, id).expect("the process's record reads"),
        Shown::Gone,
        "no process of the run lives at the command's exit 0"
    );
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    let waited = "measure-raw: the command waited for the processes the run left behind its \
                  steps, 1 in number, and none of them runs\n";
    assert!(stderr(&run).contains(waited), "{}", stderr(&run));

    let cell = Cell::new();
    fs::write(cell.at("litter"), "600\n").expect("the mark is written");
    fs::write(cell.at("release"), "fio-3.36\n").expect("the release is written");
    let run = cell.run(&[]);
    assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
    assert!(
        stderr(&run).contains("answers --version with \"fio-3.36\\n\""),
        "{}",
        stderr(&run)
    );
    cell.waited_for("litter.pid");
    let id = recorded(&cell.root, "litter.pid").expect("the left process recorded itself");
    assert_eq!(
        shown(&cell.root, id).expect("the process's record reads"),
        Shown::Running,
        "a refused admission sends the process that fio left no signal"
    );
    ended(&cell.root, id).expect("the case ends the process it made");
}

#[test]
fn a_device_the_command_s_user_cannot_write_is_refused_ahead_of_fio_with_its_name_and_access() {
    for mode in [0o400, 0o200] {
        let cell = Cell::new();
        fs::set_permissions(cell.at("device.img"), Permissions::from_mode(mode))
            .expect("the mode is set");
        let before = cell.device_length_blocks_and_last_write();
        let run = cell.run(&[]);
        // SAFETY: `geteuid` takes no argument and always succeeds.
        if unsafe { libc::geteuid() } == 0 {
            assert_eq!(run.status.code(), Some(0), "{mode:o}: {}", stderr(&run));
            continue;
        }
        assert_eq!(run.status.code(), Some(1), "{mode:o}: {}", stderr(&run));
        assert_eq!(
            stderr(&run),
            format!(
                "measure-raw: KESTRIKE_CELL_DEVICE {:?} does not open for reading and writing, \
                 the access fio's prefill takes: {}\n",
                cell.path("device.img"),
                io::Error::from_raw_os_error(libc::EACCES)
            ),
            "{mode:o}"
        );
        assert!(run.stdout.is_empty() && cell.state().is_empty(), "{mode:o}");
        assert!(!cell.started_fio(), "{mode:o}: fio started for a run");
        assert_eq!(cell.version_starts(), 0, "{mode:o}: fio started");
        assert_eq!(
            cell.device_length_blocks_and_last_write(),
            before,
            "{mode:o}"
        );
    }
}

/// One run of `command` to its end, with the time from ahead of its start to behind its exit.
fn timed(command: Command) -> (Output, Duration) {
    let began = Instant::now();
    let output = crate::restart::bounded(command, Duration::from_secs(240));
    (output, began.elapsed())
}

/// Each refusal of the preflight, of a fio of another release and of a device that the command's
/// user cannot write, comes inside [`PREFLIGHT`] of the tool's start. A row runs its refusal once,
/// as a process of its own, beside a twin that starts in the same moment: the same binary asked
/// for the tool's usage text, which does none of the preflight's work. A refusal inside the limit
/// passes its row. One at or past the limit fails where the twin came inside [`TWIN_LATE`]: the
/// host started the tool in time, and the refusal alone was late. Where the twin was late too,
/// the host gave neither process its time, and the row reads as not run, in the words of
/// [`crate::rust_lane::unrun`]. The refusal's status and the words of its diagnostic are held in
/// every row, whatever its twin took. The two cases above hold what a refusal leaves unchanged.
#[test]
fn a_refusal_of_the_preflight_comes_inside_two_seconds_of_the_tool_s_start() {
    let rows = [
        (
            "a fio of a later release",
            Some("fio-3.36\n"),
            None,
            "answers --version with",
        ),
        (
            "a fio whose release ends with no line feed",
            Some("fio-3.32"),
            None,
            "answers --version with",
        ),
        (
            "a fio that answers nothing",
            Some(""),
            None,
            "answers --version with",
        ),
        (
            "a device of mode 400",
            None,
            Some(0o400),
            "does not open for reading and writing",
        ),
        (
            "a device of mode 200",
            None,
            Some(0o200),
            "does not open for reading and writing",
        ),
    ];
    // SAFETY: `geteuid` takes no argument and always succeeds.
    let root = unsafe { libc::geteuid() } == 0;
    for (row, release, mode, refusal) in rows {
        if mode.is_some() && root {
            crate::rust_lane::unrun(&format!(
                "{row}: uid 0 opens a device of any mode, so the tool refuses none"
            ));
            continue;
        }
        let cell = Cell::new();
        if let Some(release) = release {
            fs::write(cell.at("release"), release).expect("the release is written");
        }
        if let Some(mode) = mode {
            fs::set_permissions(cell.at("device.img"), Permissions::from_mode(mode))
                .expect("the mode is set");
        }
        let ((run, took), (twin, idle)) = std::thread::scope(|scope| {
            let twin = scope.spawn(|| timed(cell.command(&["--help"])));
            let refused = timed(cell.command(&[]));
            (refused, twin.join().expect("the twin's run ends"))
        });
        assert_eq!(run.status.code(), Some(1), "{row}: {}", stderr(&run));
        assert!(stderr(&run).contains(refusal), "{row}: {}", stderr(&run));
        assert_eq!(twin.status.code(), Some(0), "{row}: {}", stderr(&twin));
        if took < PREFLIGHT {
            continue;
        }
        assert!(
            idle >= TWIN_LATE,
            "{row}: the refusal took {took:?} beside a start of the tool that took {idle:?}"
        );
        crate::rust_lane::unrun(&format!(
            "{row}: the host: the refusal took {took:?}, and a start of the tool with no work \
             took {idle:?}"
        ));
    }
}

#[test]
fn a_refused_device_leaves_the_state_directory_the_command_took_empty_and_unlocked() {
    // SAFETY: `geteuid` takes no argument and always succeeds.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let refusal = |cell: &Cell| {
        format!(
            "measure-raw: KESTRIKE_CELL_DEVICE {:?} does not open for reading and writing, the \
             access fio's prefill takes: {}\n",
            cell.path("device.img"),
            io::Error::from_raw_os_error(libc::EACCES)
        )
    };
    let unwritable = || {
        let cell = Cell::new();
        fs::set_permissions(cell.at("device.img"), Permissions::from_mode(0o400))
            .expect("the mode is set");
        cell
    };
    let cell = unwritable();
    let taken = Opens::of(&cell.at("state"));
    let run = cell.run(&[]);
    assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
    assert_eq!(stderr(&run), refusal(&cell));
    assert!(
        taken.seen(),
        "the command opens the state directory ahead of the device's refusal"
    );
    assert!(run.stdout.is_empty() && cell.state().is_empty());
    assert_eq!(cell.version_starts(), 0, "fio stated its release");
    unheld(holder(&cell));

    let cell = unwritable();
    fs::write(cell.at("state/kept"), "an earlier run's\n").expect("the entry is written");
    let run = cell.run(&[]);
    assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
    assert_eq!(
        stderr(&run),
        format!(
            "measure-raw: the state directory {:?} holds \"kept\": a raw measure starts in an \
             empty state directory\n",
            cell.path("state")
        ),
        "the state directory is read ahead of the device"
    );
    assert_eq!(cell.state(), ["kept"]);
    assert_eq!(
        fs::read(cell.at("state/kept")).expect("the entry reads"),
        b"an earlier run's\n"
    );
    assert_eq!(cell.version_starts(), 0, "fio stated its release");
}

#[test]
fn an_entry_the_fio_that_states_its_release_leaves_refuses_the_run_at_the_probe_and_stays() {
    let cell = Cell::new();
    fs::write(cell.at("leave"), "a child's\n").expect("the entry's bytes are written");
    let before = cell.device_length_blocks_and_last_write();
    let run = cell.run(&[]);
    assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
    assert_eq!(
        stderr(&run),
        format!(
            "measure-raw: the state directory {:?} holds \"left\": a raw measure starts in an \
             empty state directory\n",
            cell.path("state")
        ),
        "the probe reads the state directory behind the fio that states its release"
    );
    assert!(run.stdout.is_empty() && !cell.started_fio());
    assert_eq!(cell.state(), ["left"]);
    assert_eq!(
        fs::read(cell.at("state/left")).expect("the entry reads"),
        b"a child's\n"
    );
    assert_eq!(cell.version_starts(), 1);
    assert_eq!(cell.device_length_blocks_and_last_write(), before);
}

#[test]
fn a_limit_below_its_bound_is_refused_by_the_admission_ahead_of_fio_and_of_every_file() {
    let mut cell = Cell::new();
    cell.mark("stall");
    cell.set("KESTRIKE_CELL_LIMIT_S", &(RESERVE_S + NEED_S).to_string());
    let run = cell.run(&[]);
    assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
    assert_eq!(
        stderr(&run),
        "measure-raw: KESTRIKE_CELL_LIMIT_S of 374 is not above 374, the sum of 365, the 1 s of \
         the prefill and the 8 s of the workload's timed sections: fio-run gets the seconds \
         left of the limit less 365\n"
    );
    assert!(run.stdout.is_empty() && cell.state().is_empty() && !cell.started_fio());
    assert_eq!(cell.version_starts(), 0, "the limit is read ahead of fio");
}

#[test]
fn a_limit_at_the_least_value_of_its_bound_passes_the_admission_s_reading_of_the_limit() {
    let mut cell = Cell::new();
    cell.set(
        "KESTRIKE_CELL_LIMIT_S",
        &(RESERVE_S + NEED_S + 1).to_string(),
    );
    let run = cell.run(&[]);
    let reasons = stderr(&run);
    assert!(!reasons.contains("is not above"), "{reasons}");
    assert_eq!(
        cell.version_starts(),
        1,
        "the admission read fio's release behind the limit: {reasons}"
    );
    match run.status.code() {
        Some(0) => {
            assert_eq!(run.stdout, golden("raw-measures.txt"));
            assert_eq!(*member(&cell.record(), "exit"), Value::Integer(0));
        }
        Some(1) => {
            assert!(
                too_few_seconds(&reasons),
                "a run that took more than the admission's second is refused for the seconds \
                 left alone: {reasons}"
            );
            assert!(run.stdout.is_empty() && !cell.started_fio());
        }
        other => panic!("the command ended with {other:?}: {reasons}"),
    }
}

#[test]
fn a_run_whose_fio_or_judge_fails_records_exit_1_with_what_it_collected() {
    let cell = Cell::new();
    fs::write(cell.at("status"), "3\n").expect("the status is written");
    let run = cell.run(&[]);
    let record = refused(&cell, &run, "measure-raw: fio-run ended with exit 1");
    assert!(
        stderr(&run).contains("fio ended with exit status: 3"),
        "{}",
        stderr(&run)
    );
    let report = fs::read(cell.at("report")).expect("the report reads");
    assert_eq!(*member(&record, "samples_sha256"), digest(&report));
    assert_eq!(*member(&record, "fio_version"), text("fio-3.32"));
    nulls(&record, &RECEIPT_MEMBERS);
    assert_eq!(
        cell.state(),
        ["cell-job", "cell-record", "cell-samples", "cell-workload"]
    );

    let cell = Cell::new();
    let report = fs::read_to_string(cell.at("report")).expect("the report reads");
    assert_eq!(report.matches("\"fio-3.32\"").count(), 1);
    let newer = report.replacen("\"fio-3.32\"", "\"fio-3.33\"", 1);
    fs::write(cell.at("report"), &newer).expect("the report is written");
    let run = cell.run(&[]);
    let record = refused(&cell, &run, "measure-raw: the judge ended with exit 1");
    assert_eq!(
        cell.version_starts(),
        1,
        "the program answered --version with the release the judge takes, and the output it \
         wrote behind that answer states another"
    );
    assert!(
        stderr(&run).contains("fio version is \"fio-3.33\""),
        "{}",
        stderr(&run)
    );
    let newer = fs::read(cell.at("report")).expect("the report reads");
    assert_eq!(*member(&record, "samples_sha256"), digest(&newer));
    assert_eq!(*member(&record, "fio_version"), text("fio-3.33"));
    assert_eq!(*member(&record, "output_sha256"), digest(&newer));
    assert_eq!(*member(&record, "status"), Value::Integer(0));
    assert_eq!(cell.state(), FILES);
}

#[test]
fn a_copy_that_holds_other_bytes_behind_the_run_refuses_the_record_of_exit_0() {
    let mut cell = Cell::new();
    let named = ["raw-read-p50", "raw-write-rate"];
    cell.candidate(&targets(&named));
    let spaced = targets(&named).replacen("{\"kind\"", "{ \"kind\"", 1);
    assert_ne!(spaced, targets(&named));
    fs::write(cell.at("replace"), &spaced).expect("the other targets are written");
    let run = cell.run(&[]);
    let reason = "measure-raw: cell-targets holds other bytes behind the run than the run admitted";
    assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
    assert!(run.stdout.is_empty());
    assert!(stderr(&run).contains(reason), "{}", stderr(&run));
    let record = cell.record();
    assert_eq!(*member(&record, "exit"), Value::Integer(1));
    assert_eq!(*member(&record, "measures"), Value::Integer(0));
    assert_eq!(
        *member(&record, "targets_sha256"),
        digest(targets(&named).as_bytes())
    );
    assert_eq!(
        fs::read(cell.at("state/cell-targets")).expect("the replaced copy reads"),
        spaced.as_bytes()
    );
}

#[test]
fn a_job_file_that_holds_other_bytes_behind_the_run_refuses_the_record_of_exit_0() {
    let cell = Cell::new();
    cell.mark("tamper");
    let run = cell.run(&[]);
    let reason = "measure-raw: cell-job holds other bytes behind the run than the run admitted";
    let record = refused(&cell, &run, reason);
    let report = fs::read(cell.at("report")).expect("the report reads");
    assert_eq!(*member(&record, "samples_sha256"), digest(&report));
    assert_ne!(
        fs::read(cell.at("state/cell-job")).expect("the job reads"),
        golden("job.fio")
    );
    assert_eq!(cell.state(), FILES);
}

#[test]
fn a_fio_that_passes_its_limit_is_stopped_and_leaves_no_process() {
    let stalled = || {
        let cell = Cell::new();
        cell.mark("stall");
        cell
    };
    let (cell, run) = started_under_a_short_limit(stalled, |cell| cell.run(&[]), true);
    let record = refused(&cell, &run, "measure-raw: fio-run passed its ");
    assert!(
        stderr(&run).contains(" s and was stopped\n"),
        "{}",
        stderr(&run)
    );
    nulls(&record, &RECEIPT_MEMBERS);
    nulls(&record, &["fio_version"]);
    assert!(
        gone_within(&cell.root, "stall.pid", Duration::from_secs(10)),
        "the stalled fio still runs"
    );
    assert!(!cell.state().contains(&"cell-receipt".to_owned()));
}

#[test]
fn a_signal_to_the_command_stops_its_child_and_publishes_the_record_of_exit_1() {
    let cell = Cell::new();
    cell.mark("stall");
    let child = cell.started(Stdio::null(), Stdio::piped());
    cell.waited_for("stall.pid");
    let own = std::env::current_dir().expect("the case's working directory reads");
    let held = fs::read_link(format!("/proc/{}/cwd", child.id()));
    assert_eq!(
        held.expect("the command's working directory reads"),
        own,
        "the command keeps the working directory it started in"
    );
    signalled(&child);
    let run = crate::restart::bounded_started(child, Duration::from_secs(120));
    let reason = "measure-raw: signal 15 arrived while fio-run ran; it ended behind SIGTERM";
    let record = refused(&cell, &run, reason);
    nulls(&record, &RECEIPT_MEMBERS);
    assert!(
        gone_within(&cell.root, "stall.pid", Duration::from_secs(10)),
        "the stalled fio still runs"
    );
    assert_eq!(
        cell.state(),
        [
            "cell-job",
            "cell-receipt.part",
            "cell-record",
            "cell-samples",
            "cell-workload"
        ]
    );
}

#[test]
fn each_process_fio_left_in_a_session_of_its_own_is_waited_for_and_none_lives_at_exit_0() {
    let cell = Cell::new();
    fs::write(cell.at("detach"), "5\n12\n").expect("the mark is written");
    let run = cell.run(&[]);
    for mark in ["orphan-1.pid", "orphan-2.pid"] {
        let id = recorded(&cell.root, mark).expect("the stand-in's process recorded itself");
        assert_eq!(
            shown(&cell.root, id).expect("the process's record reads"),
            Shown::Gone,
            "{mark}: no process of the run lives at the command's exit"
        );
    }
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    assert_eq!(run.stdout, golden("raw-measures.txt"));
    assert_eq!(*member(&cell.record(), "exit"), Value::Integer(0));
    let waited = "measure-raw: the command waited for the processes the run left behind its \
                  steps, 2 in number, and none of them runs\n";
    assert!(stderr(&run).contains(waited), "{}", stderr(&run));
}

#[test]
fn a_process_that_outlives_the_wait_behind_a_signal_refuses_the_run_and_gets_no_signal() {
    let cell = Cell::new();
    fs::write(cell.at("detach"), "600\n").expect("the mark is written");
    let child = cell.started(Stdio::null(), Stdio::piped());
    cell.waited_for("orphan-1.pid");
    signalled(&child);
    let run = crate::restart::bounded_started(child, Duration::from_secs(180));
    let reason = "measure-raw: a process of the run outlived the bound: the command reaped ";
    let record = refused(&cell, &run, reason);
    assert!(
        stderr(&run).contains("and one or more still run 10 s behind signal 15; "),
        "{}",
        stderr(&run)
    );
    assert_eq!(*member(&record, "exit"), Value::Integer(1));
    nulls(&record, &["samples_sha256", "fio_version"]);
    nulls(&record, &RECEIPT_MEMBERS);
    let id = recorded(&cell.root, "orphan-1.pid").expect("the process recorded itself");
    assert_eq!(
        shown(&cell.root, id).expect("the process's record reads"),
        Shown::Running,
        "the command sent no signal to a process it holds no descriptor for"
    );
    ended(&cell.root, id).expect("the case ends the process it made");
    assert!(
        ended_within(&cell.root, "orphan-1.pid", Duration::from_secs(10)),
        "the process the case ended still runs"
    );
}

#[test]
fn a_pair_swapped_behind_the_judge_s_read_refuses_the_run_and_its_record_names_no_samples() {
    let cell = Cell::new();
    crate::stand_in::executable(&cell.at("swap-behind"), SWAP);
    let run = cell.run(&[]);
    assert!(
        cell.at("swapped").exists(),
        "the stand-in's process swapped the pair: {}",
        stderr(&run)
    );
    let mut other = fs::read(cell.at("report")).expect("the report reads");
    other.push(b'\n');
    let reason = "measure-raw: cell-samples holds other bytes at the run's end than the judge \
                  was given\n";
    let record = refused(&cell, &run, reason);
    nulls(&record, &["samples_sha256", "fio_version"]);
    nulls(&record, &RECEIPT_MEMBERS);
    assert_eq!(
        fs::read(cell.at("state/cell-samples")).expect("the samples read"),
        other
    );
    let receipt = fs::read_to_string(cell.at("state/cell-receipt")).expect("the receipt reads");
    assert!(
        receipt.contains(&hexdigest(&other)),
        "the receipt left behind binds the samples left behind: {receipt}"
    );
}

fn homed(root: &Path, other: u32) -> Option<u32> {
    let entries = fs::read_dir("/proc").expect("the process table lists");
    let ids = entries.filter_map(|entry| entry.ok()?.file_name().to_str()?.parse::<u32>().ok());
    let mut homed = ids.filter(|id| {
        let cwd = fs::read_link(format!("/proc/{id}/cwd"));
        *id != other && cwd.is_ok_and(|cwd| cwd == root)
    });
    homed.next()
}

fn cloned_with_no_exit_signal() -> io::Result<()> {
    let none: libc::c_long = 0;
    // SAFETY: With zero flags, `clone` ignores the TID and TLS arguments and accepts a null
    // stack pointer because the child has a separate address space.
    let made = unsafe { libc::syscall(libc::SYS_clone, none, none, none, none, none, none) };
    match made {
        -1 => Err(io::Error::last_os_error()),
        0 => {
            let last = libc::c_long::from(u32::MAX);
            // SAFETY: POSIX guarantees that `sleep` and `_exit` are async-signal-safe.
            unsafe {
                if libc::syscall(libc::SYS_close_range, none, last, none, none, none, none) != 0 {
                    libc::_exit(1);
                }
                libc::sleep(300);
                libc::_exit(0)
            }
        }
        _ => Ok(()),
    }
}

#[test]
fn a_start_that_holds_a_running_child_made_by_clone_with_no_exit_signal_is_refused() {
    let cell = Cell::new();
    let mut command = cell.command(&[]);
    command
        .current_dir(&cell.root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // SAFETY: `cloned_with_no_exit_signal` calls async-signal-safe functions alone.
    unsafe { command.pre_exec(cloned_with_no_exit_signal) };
    let child = command.spawn().expect("the tool starts");
    drop(command);
    let id = homed(&cell.root, child.id()).expect("the child the start made runs");
    fs::write(cell.at("clone.pid"), format!("{id}\n")).expect("the id is recorded");
    let run = crate::restart::bounded_started(child, Duration::from_secs(240));
    assert_eq!(
        shown(&cell.root, id).expect("the process's record reads"),
        Shown::Running,
        "the child made by clone runs through the command's whole run"
    );
    ended(&cell.root, id).expect("the case ends the process it made");
    assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
    assert_eq!(
        stderr(&run),
        "measure-raw: the command holds a child that runs at its start: it waits for every \
         child of its own, so it starts with none\n"
    );
    assert!(run.stdout.is_empty() && cell.state().is_empty() && !cell.started_fio());
}

#[test]
fn a_diagnostic_past_the_file_size_limit_is_an_error_of_its_write_and_keeps_the_exit() {
    type Change = fn(&mut Cell);
    let rows: [(Change, i32); 2] = [
        (|cell| cell.unset("KESTRIKE_CELL_LIMIT_S"), 2),
        (
            |cell| cell.set("KESTRIKE_CELL_LIMIT_S", &RESERVE_S.to_string()),
            1,
        ),
    ];
    for (change, code) in rows {
        let mut cell = Cell::new();
        change(&mut cell);
        let said = File::create_new(cell.at("said")).expect("a file for standard error");
        let limited = "ulimit -f 0 && exec \"$@\"";
        let child = cell
            .under("sh", &["-c", limited, "sh", BINARY], &[])
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::from(said))
            .spawn()
            .expect("the shell starts");
        let run = crate::restart::bounded_started(child, Duration::from_secs(240));
        assert_eq!(run.status.code(), Some(code), "{:?}", run.status);
        let said = fs::read(cell.at("said")).expect("the file reads");
        assert_eq!(said, b"", "the limit of 0 bytes takes no byte");
        assert!(run.stdout.is_empty() && cell.state().is_empty() && !cell.started_fio());
    }
}

#[test]
fn a_standard_error_that_takes_no_byte_leaves_the_refused_run_its_record_inside_the_limit() {
    let blocked = |cell: &Cell| {
        let (reader, writer) = full_pipe();
        let child = cell.started_with(Stdio::null(), Stdio::piped(), Stdio::from(writer));
        let run = crate::restart::bounded_started(child, Duration::from_secs(200));
        drop(reader);
        run
    };
    let (cell, run) = started_under_a_short_limit(Cell::new, blocked, false);
    assert_eq!(run.status.code(), Some(1));
    assert!(run.stdout.is_empty());
    let record = cell.record();
    assert_eq!(*member(&record, "exit"), Value::Integer(1));
    assert_eq!(*member(&record, "measures"), Value::Integer(0));
    assert!(cell.started_fio());
}

#[test]
fn a_standard_output_that_takes_no_byte_holds_the_lines_until_a_signal_ends_the_wait() {
    let cell = Cell::new();
    let (mut reader, writer) = full_pipe();
    let child = cell.started_with(Stdio::null(), Stdio::from(writer), Stdio::piped());
    let unmet = "the command holds no second descriptor of its standard output, which it opens \
                 for the write of the lines once cell-record is published";
    waited_until(unmet, || writing(&child));
    signalled(&child);
    let run = crate::restart::bounded_started(child, Duration::from_secs(120));
    assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
    let reason = "measure-raw: the lines are not written whole inside the limit with no signal \
                  recorded: signal 15 arrived; cell-record states exit 0\n";
    assert!(stderr(&run).contains(reason), "{}", stderr(&run));
    let record = cell.record();
    assert_eq!(*member(&record, "exit"), Value::Integer(0));
    assert_eq!(*member(&record, "measures"), Value::Integer(7));
    let mut held = Vec::new();
    reader.read_to_end(&mut held).expect("the pipe reads");
    assert!(
        held.iter().all(|byte| *byte == b'x'),
        "the pipe holds the case's own bytes alone"
    );
}

#[test]
fn a_start_with_sigterm_or_sigchld_ignored_is_refused_with_no_file() {
    let rows = [
        (
            "--ignore-signal=TERM",
            "measure-raw: SIGTERM is ignored at the command's start, so a supervisor would \
             take no stop from the command\n",
        ),
        (
            "--ignore-signal=CHLD",
            "measure-raw: SIGCHLD is ignored, so the child's exit cannot be read\n",
        ),
    ];
    for (window, reason) in rows {
        let cell = Cell::new();
        let command = cell.under("env", &[window, BINARY], &[]);
        let run = crate::restart::bounded(command, Duration::from_secs(240));
        assert_eq!(run.status.code(), Some(1), "{window}: {}", stderr(&run));
        assert_eq!(stderr(&run), reason, "{window}");
        assert!(run.stdout.is_empty() && cell.state().is_empty() && !cell.started_fio());
    }
}

#[test]
fn a_tools_file_the_command_s_user_may_not_execute_is_refused_with_no_file() {
    let mut cell = Cell::new();
    fs::copy(BINARY, cell.at("tools")).expect("the tools are copied");
    fs::set_permissions(cell.at("tools"), Permissions::from_mode(0o411)).expect("the mode is set");
    let tools = cell.path("tools");
    cell.set("KESTRIKE_CELL_TOOLS", &tools);
    let run = cell.run(&[]);
    // SAFETY: `geteuid` takes no argument and always succeeds.
    if unsafe { libc::geteuid() } == 0 {
        assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
        return;
    }
    assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
    let reason = "is no file the command's user may execute: ";
    assert!(stderr(&run).contains(reason), "{}", stderr(&run));
    assert!(run.stdout.is_empty() && cell.state().is_empty() && !cell.started_fio());
}

#[test]
fn a_record_that_is_not_published_prints_no_line_and_lines_not_written_leave_exit_0() {
    let cell = Cell::new();
    cell.mark("plant");
    let run = cell.run(&[]);
    assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
    assert!(run.stdout.is_empty());
    let reason = "measure-raw: cell-record is not published: cell-record: ";
    assert!(stderr(&run).contains(reason), "{}", stderr(&run));
    assert_eq!(
        fs::read(cell.at("state/cell-record")).expect("the planted entry reads"),
        b"another writer's\n"
    );
    assert_eq!(cell.state(), FILES, "no staging name is left");

    let cell = Cell::new();
    let full = File::options()
        .write(true)
        .open("/dev/full")
        .expect("the full device opens");
    let child = cell.started(Stdio::null(), Stdio::from(full));
    let run = crate::restart::bounded_started(child, Duration::from_secs(240));
    assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
    let reason = "measure-raw: the lines are not written whole inside the limit with no signal \
                  recorded: ";
    assert!(stderr(&run).contains(reason), "{}", stderr(&run));
    assert!(
        stderr(&run).contains("cell-record states exit 0\n"),
        "{}",
        stderr(&run)
    );
    let record = cell.record();
    assert_eq!(*member(&record, "exit"), Value::Integer(0));
    assert_eq!(*member(&record, "measures"), Value::Integer(7));
}

#[test]
fn each_word_prints_a_usage_text_of_its_own_and_a_fault_the_word_s_usage_lines() {
    let mut cell = Cell::new();
    cell.variables.clear();
    for word in ["sweep", "point", "condition"] {
        let opening = format!("usage: measure-raw {word} --drive PATH=SERIAL ");
        let run = cell.run(&[word, "--help"]);
        assert_eq!(run.status.code(), Some(0), "{word}: {}", stderr(&run));
        let text = String::from_utf8(run.stdout).expect("UTF-8");
        assert!(text.starts_with(&opening), "{text}");
        assert!(
            text.contains(&format!("\n       measure-raw {word} --help\n")),
            "{text}"
        );
        assert!(run.stderr.is_empty(), "{word}");
        let run = cell.run(&[word, "--bogus", "1"]);
        assert_eq!(run.status.code(), Some(2), "{word}: {}", stderr(&run));
        let more = if word == "sweep" { "" } else { " or more" };
        let fault = format!("measure-raw: {word} takes one --drive{more}\n{opening}");
        assert!(stderr(&run).starts_with(&fault), "{}", stderr(&run));
        assert!(
            stderr(&run).ends_with(&format!("measure-raw {word} --help\n")),
            "{}",
            stderr(&run)
        );
    }
}

#[test]
fn a_word_refuses_a_regular_file_as_its_drive_and_starts_no_fio() {
    let cell = Cell::new();
    let drive = format!("{}=SERIAL", cell.path("device.img"));
    let (fio, record) = (cell.path("fio"), cell.path("record"));
    let before = cell.device_length_blocks_and_last_write();
    let status = fs::read_to_string("/proc/self/status").expect("the case's own status");
    let allowed = status.split("Cpus_allowed_list:\t").nth(1);
    let allowed = allowed.and_then(|list| list.split([',', '-', '\n']).next());
    let run = cell.run(&[
        "condition",
        "--drive",
        &drive,
        "--condition",
        "fresh",
        "--cpus",
        allowed.expect("the case's own processors"),
        "--limit-s",
        "60",
        "--fio",
        &fio,
        "--record",
        &record,
    ]);
    assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
    let reason = format!(
        "measure-raw condition: {:?} is no block device\n",
        cell.path("device.img")
    );
    assert_eq!(stderr(&run), reason);
    assert!(run.stdout.is_empty() && !cell.at("record").exists());
    assert!(!cell.started_fio() && cell.version_starts() == 0);
    assert_eq!(cell.device_length_blocks_and_last_write(), before);
}
