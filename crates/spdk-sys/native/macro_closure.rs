//! Writes a preprocessed header that keeps the macro definitions an allowlist reaches.
//!
//! Usage: `macro_closure <header> <output> <allowlist pattern> <preprocessor command...>`
//!
//! The output keeps the header's line numbers and copies every header line except a discarded
//! `#define` or `#undef`, which becomes an empty line. `macro_closure` keeps a macro when the
//! pattern matches its whole name, when a kept definition names it, or when a `#pragma` line
//! names it, and keeps `#undef` directives outside `<built-in>` and `<command line>` regions.
//! It discards each other `#define`, and each `#define` and `#undef` under a line marker of
//! `<built-in>` or `<command line>`; the preprocessor command supplies the built-in and
//! command-line definitions again.
//!
//! Before the output is opened, the preprocessor command expands each kept macro twice: behind
//! the header's kept definitions and behind the header's full set of definitions, each
//! expansion at line 1 of a file named `probe`. A pasted name can reach a definition that no
//! kept definition names, so the two results must agree line for line. `macro_closure` rejects
//! a kept definition that names `__COUNTER__`, since its expansion consumes counter state that
//! the kept definitions cannot replay. A name or number continues outside ASCII when a
//! non-white-space character above `0x7f` immediately follows its ASCII prefix. If a line
//! marker's number, a `#define` or `#undef` name, the word `pragma`, or a defined name
//! referenced by a read definition or a `#pragma` operand continues so, `macro_closure` reports
//! `<file>: line <n>: a name or a number continues outside ASCII` ahead of the preprocessor.
//!
//! `macro_closure` starts the preprocessor through `posix_spawnp` with SIGPIPE and SIGXFSZ at
//! their default dispositions, set in the spawn's attributes; the preprocessor inherits the
//! signal mask, and `macro_closure` keeps its own dispositions. It writes the preprocessor's
//! input and reads both of its streams in one `poll` loop, and waits for the preprocessor
//! using the pidfd that `pidfd_open` returns immediately after `posix_spawnp` returns. Where
//! the starter ignores SIGCHLD the kernel reaps the preprocessor at its end, and the wait's
//! error is the refusal.
//!
//! `macro_closure` drains an over-limit stream to EOF and reports the size error once the
//! preprocessor exits. Where a stream passes the bound by 2^32 bytes, or a read or the poll
//! fails, `macro_closure` closes all three pipes and returns the error immediately. A
//! preprocessor that ignores the closed pipes can continue running after `macro_closure`
//! returns.
//!
//! Exit 0 writes nothing to either stream. Each refusal is one message on standard error,
//! opened by `macro_closure: `, and exit 1; the message of a failed preprocessor ends with the
//! last 2,000 characters of the preprocessor's standard error, line feeds included. A refusal
//! ahead of the write leaves the output path as it stood.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{CString, OsStr, OsString, c_char, c_int, c_long, c_short, c_uint};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::string::{String, ToString};
use std::vec::Vec;
use std::{format, iter, ptr};

include!("pattern.rs");

/// The most bytes `exchanged` discards from a pipe past its bound.
const DRAIN: u64 = 1 << 32;
/// A write of up to `PIPE_BUF` bytes to a pipe that `poll` reports writable returns without
/// blocking.
const PIPE_BUF: usize = 4096;
const POLLIN: i16 = 1;
const POLLOUT: i16 = 4;
const SIGPIPE: c_int = 13;
const SIGXFSZ: c_int = 25;
const POSIX_SPAWN_SETSIGDEF: c_short = 4;
const SYS_PIDFD_OPEN: c_long = 434;
const P_PIDFD: c_int = 3;
const WEXITED: c_int = 4;
const CLD_EXITED: c_int = 1;

/// The record `poll` reads and writes for one descriptor, in the layout of `struct pollfd`.
#[repr(C)]
struct PollFd {
    fd: c_int,
    events: i16,
    revents: i16,
}

/// Storage for one `sigset_t`, `posix_spawnattr_t` or `posix_spawn_file_actions_t`. The largest
/// of the three in glibc and in musl is the 336 bytes of `posix_spawnattr_t`, and each aligns
/// to 8 bytes, as `u64` does.
#[repr(C)]
struct Opaque([u64; 64]);

/// The record `waitid` fills for a child, in the layout of `siginfo_t` on 64-bit Linux: 128 bytes
/// with `si_code` at offset 8 and `si_status` at offset 24.
#[repr(C)]
struct ChildInfo {
    signo: c_int,
    errno: c_int,
    code: c_int,
    pad: c_int,
    pid: c_int,
    uid: c_uint,
    status: c_int,
    rest: [c_int; 25],
}

const _: () = assert!(size_of::<usize>() == 8 && size_of::<ChildInfo>() == 128);

unsafe extern "C" {
    fn poll(fds: *mut PollFd, count: u64, timeout: c_int) -> c_int;
    fn sigemptyset(set: *mut Opaque) -> c_int;
    fn sigaddset(set: *mut Opaque, signal: c_int) -> c_int;
    fn posix_spawnattr_init(attributes: *mut Opaque) -> c_int;
    fn posix_spawnattr_setsigdefault(attributes: *mut Opaque, signals: *const Opaque) -> c_int;
    fn posix_spawnattr_setflags(attributes: *mut Opaque, flags: c_short) -> c_int;
    fn posix_spawnattr_destroy(attributes: *mut Opaque) -> c_int;
    fn posix_spawn_file_actions_init(actions: *mut Opaque) -> c_int;
    fn posix_spawn_file_actions_adddup2(actions: *mut Opaque, from: c_int, to: c_int) -> c_int;
    fn posix_spawn_file_actions_destroy(actions: *mut Opaque) -> c_int;
    fn posix_spawnp(
        pid: *mut c_int,
        program: *const c_char,
        actions: *const Opaque,
        attributes: *const Opaque,
        argv: *const *const c_char,
        envp: *const *const c_char,
    ) -> c_int;
    fn syscall(number: c_long, ...) -> c_long;
    fn waitid(kind: c_int, id: c_uint, info: *mut ChildInfo, options: c_int) -> c_int;
}

#[cfg(not(test))]
fn main() -> std::process::ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    std::process::ExitCode::from(run(&args, &mut std::io::stderr()))
}

/// Runs on `args`, the arguments behind the program's name, and returns the exit code.
pub fn run(args: &[OsString], stderr: &mut dyn Write) -> u8 {
    run_within(args, stderr, LIMIT)
}

/// [`run`] with `limit` as the bound on the bytes of the header and of each of the
/// preprocessor's two streams.
pub fn run_within(args: &[OsString], stderr: &mut dyn Write, limit: u64) -> u8 {
    match closure(args, limit) {
        Ok(()) => 0,
        Err(line) => {
            let _ = writeln!(stderr, "macro_closure: {line}");
            1
        }
    }
}

fn closure(args: &[OsString], limit: u64) -> Result<(), String> {
    let [header, output, allowlist, cpp @ ..] = args else {
        return Err(
            "usage: macro_closure <header> <output> <allowlist pattern> \
                    <preprocessor command...>"
                .into(),
        );
    };
    let allowlist = allowlist
        .to_str()
        .ok_or("the allowlist pattern is not UTF-8")?;
    let allowlist = Pattern::compile(allowlist)?;
    let text = File::open(header)
        .map_err(|error| error.to_string())
        .and_then(|file| read_closed(file, limit))
        .map_err(|reason| format!("cannot read {}: {reason}", shown(header)))?;
    let lines: Vec<&str> = text.split('\n').collect();
    if let Some(index) = lines.iter().position(|line| continues_outside(line)) {
        return Err(continued(header, index));
    }
    let mut bodies: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut supplied = BTreeSet::new();
    let mut origin = None;
    for (index, line) in lines.iter().enumerate() {
        if let Some(file) = marker(line) {
            origin = Some(file);
        } else if let Some((name, body)) = directive(line) {
            bodies.entry(name).or_default().push(body);
            if matches!(origin, Some("<built-in>" | "<command line>")) {
                supplied.insert(index);
            }
        }
    }
    let allowed: Vec<&str> = bodies
        .keys()
        .copied()
        .filter(|name| allowlist.full_match(name))
        .collect();
    if allowed.is_empty() {
        let header = shown(header);
        return Err(format!("no definition in {header} matches the allowlist"));
    }
    let operands = lines.iter().filter_map(|line| pragma(line));
    let mut touched = operands.clone().flat_map(touching);
    if let Some(name) = touched.find(|name| bodies.contains_key(name)) {
        return Err(continued(header, line_of(&text, name)));
    }
    let roots = operands
        .flat_map(identifiers)
        .filter(|name| bodies.contains_key(name));
    let mut kept: BTreeSet<&str> = allowed.iter().copied().collect();
    let mut pending: Vec<&str> = allowed.iter().copied().chain(roots).collect();
    while let Some(name) = pending.pop() {
        let Some(definitions) = bodies.get(name) else {
            continue;
        };
        kept.insert(name);
        for body in definitions {
            let read = |name: &&str| bodies.contains_key(name) || *name == "__COUNTER__";
            if let Some(name) = touching(body).find(read) {
                return Err(continued(header, line_of(&text, name)));
            }
            let reached = identifiers(body).filter(|name| bodies.contains_key(name));
            pending.extend(reached.filter(|name| !kept.contains(name)));
        }
    }
    let counted = |name: &&str| {
        let names_counter = |body: &&str| identifiers(body).any(|word| word == "__COUNTER__");
        bodies
            .get(name)
            .is_some_and(|definitions| definitions.iter().any(names_counter))
    };
    if let Some(name) = kept.iter().copied().find(counted) {
        return Err(format!(
            "{name} names __COUNTER__, whose state the kept definitions cannot replay"
        ));
    }
    let kept_lines: Vec<&str> = lines
        .iter()
        .enumerate()
        .map(|(index, &line)| match directive(line) {
            Some((name, _))
                if !(line.starts_with("#undef") || kept.contains(name))
                    || supplied.contains(&index) =>
            {
                ""
            }
            _ => line,
        })
        .collect();
    let defined = |line: &&str| directive(line).is_some();
    let reduced = expansions(
        cpp,
        kept_lines.iter().copied().filter(defined),
        &kept,
        limit,
    )?;
    let full = expansions(cpp, lines.iter().copied().filter(defined), &kept, limit)?;
    if reduced != full {
        let (reduced, full): (BTreeSet<&str>, BTreeSet<&str>) = (
            reduced.iter().map(String::as_str).collect(),
            full.iter().map(String::as_str).collect(),
        );
        let only_kept = listed(reduced.difference(&full).copied().take(10));
        let only_full = listed(full.difference(&reduced).copied().take(10));
        return Err(format!(
            "the kept definitions change these expansions; kept definitions: {only_kept}; \
             all definitions: {only_full}"
        ));
    }
    written(output.as_ref(), |out| {
        out.write_all(kept_lines.join("\n").as_bytes())
    })
    .map_err(|error| format!("cannot write {}: {error}", shown(output)))
}

/// Runs the preprocessor on `definitions` followed by one probe for each kept name, and returns
/// the rows of its output. Each probe opens with `#line 1 "probe"`, so a probe's expansion holds
/// the same source position whatever definitions precede it. The rows' labels must equal the
/// double-quoted names in `kept` iteration order.
fn expansions<'a>(
    cpp: &[OsString],
    definitions: impl Iterator<Item = &'a str>,
    kept: &BTreeSet<&str>,
    limit: u64,
) -> Result<Vec<String>, String> {
    let mut input = String::new();
    for line in definitions {
        input.push_str(line);
        input.push('\n');
    }
    for name in kept {
        input.push_str(&format!("#line 1 \"probe\"\n\"{name}\" {name}\n"));
    }
    let stdout = preprocessed(cpp, input.as_bytes(), limit)?;
    let rows: Vec<String> = stdout
        .split('\n')
        .filter(|line| !line.trim_matches(is_space).is_empty())
        .map(String::from)
        .collect();
    let labels = rows.iter().map(|row| {
        row.trim_start_matches(is_space)
            .split(is_space)
            .next()
            .unwrap_or_default()
    });
    if !labels.eq(kept.iter().map(|name| format!("\"{name}\""))) {
        return Err("the preprocessor printed other rows than one per kept macro".into());
    }
    Ok(rows)
}

fn preprocessed(cpp: &[OsString], input: &[u8], limit: u64) -> Result<String, String> {
    let [program, arguments @ ..] = cpp else {
        return Err("cannot start the preprocessor: the command is empty".into());
    };
    let child = started(program, arguments).map_err(|error| {
        let program = one_line(&shown(program));
        format!("cannot start the preprocessor {program}: {error}")
    })?;
    let exchange = exchanged(child.stdin, input, child.streams, limit);
    // A cut exchange carries an error of a pipe, which `preprocessed` returns without waiting
    // for the child. Every other exchange ends when both streams close; if `child.process`
    // holds a descriptor, `preprocessed` calls `waited` ahead of returning any error.
    let passed = match exchange.cut {
        true => Ok(false),
        false => child.process.and_then(|process| waited(&process)),
    };
    exchange.fed?;
    let named = |text: Result<String, String>, name: &str| {
        text.map_err(|reason| format!("cannot read the preprocessor's {name}: {reason}"))
    };
    let [stdout, stderr] = exchange.read;
    let (stdout, stderr) = (
        named(stdout, "standard output")?,
        named(stderr, "standard error")?,
    );
    if !passed.map_err(|error| format!("cannot wait for the preprocessor: {error}"))? {
        let count = stderr.chars().count();
        let tail: String = stderr.chars().skip(count.saturating_sub(2000)).collect();
        return Err(format!("the preprocessor failed: {tail}"));
    }
    Ok(stdout)
}

/// A started preprocessor: the write end of its standard input, the read ends of its standard
/// output and standard error, and a descriptor of its process, or the error of opening one.
struct Started {
    process: io::Result<OwnedFd>,
    stdin: io::PipeWriter,
    streams: [io::PipeReader; 2],
}

/// Starts `program` with `arguments` and the calling process's environment, a pipe as each of
/// its three standard streams, and attempts to open a descriptor of the new process with
/// `pidfd_open` immediately after `spawned` returns. The parent drops its copies of the
/// child-side pipe ends when `started` returns.
fn started(program: &OsStr, arguments: &[OsString]) -> io::Result<Started> {
    let text = |bytes: &[u8]| CString::new(bytes).map_err(io::Error::from);
    let argv = iter::once(program)
        .chain(arguments.iter().map(OsString::as_os_str))
        .map(|argument| text(argument.as_bytes()))
        .collect::<io::Result<Vec<CString>>>()?;
    let env = std::env::vars_os()
        .map(|(key, value)| text(&[key.as_bytes(), b"=", value.as_bytes()].concat()))
        .collect::<io::Result<Vec<CString>>>()?;
    let (input, stdin) = io::pipe()?;
    let (stdout, output) = io::pipe()?;
    let (stderr, error) = io::pipe()?;
    let stdio = [input.as_raw_fd(), output.as_raw_fd(), error.as_raw_fd()];
    let pid = spawned(&argv, &env, stdio)?;
    let flags: c_long = 0;
    // SAFETY: `pidfd_open` reads its two arguments by value and returns a new descriptor or -1.
    let fd = unsafe { syscall(SYS_PIDFD_OPEN, c_long::from(pid), flags) };
    let process = match c_int::try_from(fd) {
        // SAFETY: `pidfd_open` returned `fd` as a new open descriptor, which this `OwnedFd`
        // alone owns and closes.
        Ok(fd) if fd >= 0 => Ok(unsafe { OwnedFd::from_raw_fd(fd) }),
        _ => Err(io::Error::last_os_error()),
    };
    Ok(Started {
        process,
        stdin,
        streams: [stdout, stderr],
    })
}

/// Calls `posix_spawnp` on `argv[0]` with `argv`, `env` and `stdio` as the child's descriptors
/// 0, 1 and 2, and returns the child's process number. The spawn attributes set SIGPIPE and
/// SIGXFSZ to their default dispositions in the child, and the child inherits the caller's
/// signal mask. The caller retains its signal dispositions.
fn spawned(argv: &[CString], env: &[CString], stdio: [c_int; 3]) -> io::Result<c_int> {
    let checked = |code: c_int| match code {
        0 => Ok(()),
        code => Err(io::Error::from_raw_os_error(code)),
    };
    let ended = |texts: &[CString]| -> Vec<*const c_char> {
        let pointers = texts.iter().map(|text| text.as_ptr());
        pointers.chain(iter::once(ptr::null())).collect()
    };
    let (argv, env) = (ended(argv), ended(env));
    let (mut defaults, mut attributes, mut actions) =
        (Opaque([0; 64]), Opaque([0; 64]), Opaque([0; 64]));
    let mut pid = 0;
    // SAFETY: `defaults`, `attributes` and `actions` are live `Opaque` values of 64 `u64`
    // words each, which hold a `sigset_t`, a `posix_spawnattr_t` or a
    // `posix_spawn_file_actions_t`. `sigemptyset` and the two `init` calls initialise their
    // objects before any other call reads them. `spawned` destroys `attributes` and `actions`
    // once each, after their `init` calls succeed. `argv` and `env` end with a null pointer,
    // and each other pointer of theirs names a NUL-terminated string that outlives the call.
    // `argv[0]` is the program's name, which `started` puts first.
    unsafe {
        if sigemptyset(&mut defaults) != 0
            || sigaddset(&mut defaults, SIGPIPE) != 0
            || sigaddset(&mut defaults, SIGXFSZ) != 0
        {
            return Err(io::Error::last_os_error());
        }
        checked(posix_spawnattr_init(&mut attributes))?;
        if let Err(error) = checked(posix_spawn_file_actions_init(&mut actions)) {
            posix_spawnattr_destroy(&mut attributes);
            return Err(error);
        }
        let mut spawn = || {
            checked(posix_spawnattr_setsigdefault(&mut attributes, &defaults))?;
            checked(posix_spawnattr_setflags(
                &mut attributes,
                POSIX_SPAWN_SETSIGDEF,
            ))?;
            for (to, from) in (0..).zip(stdio) {
                checked(posix_spawn_file_actions_adddup2(&mut actions, from, to))?;
            }
            let (program, argv, env) = (argv[0], argv.as_ptr(), env.as_ptr());
            checked(posix_spawnp(
                &mut pid,
                program,
                &actions,
                &attributes,
                argv,
                env,
            ))
        };
        let spawned = spawn();
        posix_spawn_file_actions_destroy(&mut actions);
        posix_spawnattr_destroy(&mut attributes);
        spawned.map(|()| pid)
    }
}

/// Waits through `waitid` for the process that the descriptor `process` names, and returns
/// `true` where it exited with status 0.
fn waited(process: &OwnedFd) -> io::Result<bool> {
    let mut info = ChildInfo {
        signo: 0,
        errno: 0,
        code: 0,
        pad: 0,
        pid: 0,
        uid: 0,
        status: 0,
        rest: [0; 25],
    };
    loop {
        // SAFETY: `info` is a writable record of the size and layout of `siginfo_t` that
        // outlives the call, and `process` is an open descriptor for the length of the call.
        let ended = unsafe {
            waitid(
                P_PIDFD,
                process.as_raw_fd().cast_unsigned(),
                &mut info,
                WEXITED,
            )
        };
        if ended == 0 {
            return Ok(info.code == CLD_EXITED && info.status == 0);
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

pub struct Exchange {
    /// The message of a failed write of the input, for every error but `BrokenPipe`.
    pub fed: Result<(), String>,
    /// The text of each pipe, or the reason it has none.
    pub read: [Result<String, String>; 2],
    /// `true` where `exchanged` closed the three pipes ahead of the ends of `pipes`.
    pub cut: bool,
}

/// Writes `input` to `stdin` and reads both of `pipes` to their ends in one `poll` loop, so a
/// child that fills one pipe before it drains another makes progress. `exchanged` closes `stdin`
/// after the last byte of `input`, a zero-byte write, or a write error other than
/// `Interrupted`, and keeps up to `limit` bytes of each pipe for `decoded`. At the first byte of
/// a pipe past `limit` it drops that pipe's bytes, records `over(limit)` and reads on,
/// counting. It closes all three pipes on a read or poll error other than `Interrupted`, or
/// when either pipe's byte count exceeds `limit.saturating_add(DRAIN)`.
pub fn exchanged<W: Write + AsRawFd, P: Read + AsRawFd>(
    stdin: W,
    mut input: &[u8],
    pipes: [P; 2],
    limit: u64,
) -> Exchange {
    let (mut stdin, mut open) = (Some(stdin), pipes.map(Some));
    let mut kept: [Result<Vec<u8>, String>; 2] = [Ok(Vec::new()), Ok(Vec::new())];
    let (mut fed, mut cut) = (Ok(()), false);
    let (mut seen, mut buffer) = ([0u64; 2], [0u8; 1 << 16]);
    loop {
        if input.is_empty() {
            stdin = None;
        }
        if stdin.is_none() && open.iter().all(Option::is_none) {
            break;
        }
        let polled = |fd: Option<c_int>, events| PollFd {
            fd: fd.unwrap_or(-1),
            events,
            revents: 0,
        };
        let mut fds = [
            polled(stdin.as_ref().map(AsRawFd::as_raw_fd), POLLOUT),
            polled(open[0].as_ref().map(AsRawFd::as_raw_fd), POLLIN),
            polled(open[1].as_ref().map(AsRawFd::as_raw_fd), POLLIN),
        ];
        // SAFETY: `fds` is an array of three `PollFd` records that outlives the call, and the
        // count passed is 3.
        if unsafe { poll(fds.as_mut_ptr(), 3, -1) } < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            kept = [0, 1].map(|_| Err(error.to_string()));
            cut = true;
        }
        if let Some(pipe) = stdin.as_mut().filter(|_| fds[0].revents != 0 && !cut) {
            let wrote = pipe.write(&input[..input.len().min(PIPE_BUF)]);
            match wrote {
                Ok(count) if count > 0 => input = &input[count..],
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) if error.kind() == io::ErrorKind::BrokenPipe => stdin = None,
                wrote => {
                    let error = wrote.err().unwrap_or(io::ErrorKind::WriteZero.into());
                    fed = Err(format!("cannot write to the preprocessor: {error}"));
                    stdin = None;
                }
            }
        }
        for at in 0..2 {
            let ready = fds[at + 1].revents != 0 && !cut;
            let Some(pipe) = open[at].as_mut().filter(|_| ready) else {
                continue;
            };
            match pipe.read(&mut buffer) {
                Ok(0) => open[at] = None,
                Ok(count) => {
                    seen[at] = seen[at].saturating_add(u64::try_from(count).unwrap_or(u64::MAX));
                    if seen[at] > limit {
                        kept[at] = Err(over(limit));
                    } else if let Ok(bytes) = &mut kept[at] {
                        bytes.extend_from_slice(&buffer[..count]);
                    }
                    cut |= seen[at] > limit.saturating_add(DRAIN);
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => {
                    if seen[at] <= limit {
                        kept[at] = Err(error.to_string());
                    }
                    cut = true;
                }
            }
        }
        if cut {
            (stdin, open) = (None, [None, None]);
        }
    }
    let read = kept.map(|kept| kept.and_then(decoded));
    Exchange { fed, read, cut }
}

/// `listed` encloses each item in single quotes, escapes `\`, tab, `'` and the other ASCII control
/// characters, and keeps each non-ASCII character as it is. Each row from `expansions` has a
/// double-quoted label as its first token.
fn listed<'a>(items: impl Iterator<Item = &'a str>) -> String {
    let items: Vec<String> = items.map(quoted).collect();
    format!("[{}]", items.join(", "))
}

fn quoted(text: &str) -> String {
    let mut out = String::from('\'');
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\'' => out.push_str("\\'"),
            c if c < ' ' || c == '\x7f' => out.push_str(&format!("\\x{:02x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('\'');
    out
}

/// Returns `true` where `line` is a line marker `# <number> "<file>"` whose number holds a
/// character above `0x7f`, a `#define` or `#undef` whose name continues outside ASCII, or a
/// `#pragma` line whose word `pragma` does.
fn continues_outside(line: &str) -> bool {
    let number = |rest: &str| {
        let run = rest.find(|c: char| c.is_ascii() && !c.is_ascii_digit() || is_space(c));
        let (number, after) = rest.split_at(run.unwrap_or(rest.len()));
        let file = after.strip_prefix(" \"");
        !number.is_ascii() && file.is_some_and(|file| file.contains('"'))
    };
    line.strip_prefix("# ").is_some_and(number)
        || directive(line).is_some_and(|(_, body)| outside(body))
        || pragma(line).is_some_and(outside)
}

/// Yields each name of `identifiers(text)` that continues outside ASCII on its right, or whose
/// preceding run contains an ASCII letter or `_` followed by a character above `0x7f`.
fn touching(text: &str) -> impl Iterator<Item = &str> {
    identifiers(text).filter(move |name| {
        let at = name.as_ptr().addr() - text.as_ptr().addr();
        let ends = |c: char| is_space(c) || c.is_ascii() && !c.is_ascii_alphanumeric() && c != '_';
        let start = text[..at].char_indices().rev().find(|&(_, c)| ends(c));
        let run = &text[start.map_or(0, |(end, c)| end + c.len_utf8())..at];
        let letter = run.find(|c: char| c.is_ascii_alphabetic() || c == '_');
        letter.is_some_and(|first| !run[first..].is_ascii()) || name_len(&text[at..]) > name.len()
    })
}

fn marker(line: &str) -> Option<&str> {
    let rest = line.strip_prefix("# ")?;
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    let (file, _) = rest[digits..].strip_prefix(" \"")?.split_once('"')?;
    Some(file)
}

fn directive(line: &str) -> Option<(&str, &str)> {
    let rest = line
        .strip_prefix("#define ")
        .or_else(|| line.strip_prefix("#undef "))?;
    if !rest.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
        return None;
    }
    Some(rest.split_at(word_len(rest)))
}

fn pragma(line: &str) -> Option<&str> {
    let rest = line.strip_prefix('#')?.trim_start_matches(is_space);
    let rest = rest.strip_prefix("pragma")?;
    (word_len(rest) == 0).then_some(rest)
}

/// Scans `text` from left to right and yields each run of ASCII letters, digits and `_` that
/// opens with a letter or `_`, so `0x1fUL` yields `x1fUL`.
fn identifiers(text: &str) -> impl Iterator<Item = &str> {
    let mut at = 0;
    std::iter::from_fn(move || {
        while let Some(&byte) = text.as_bytes().get(at) {
            if byte.is_ascii_alphabetic() || byte == b'_' {
                let start = at;
                at += word_len(&text[at..]);
                return Some(&text[start..at]);
            }
            at += 1;
        }
        None
    })
}
