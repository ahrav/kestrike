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
//! The preprocessor starts with SIGXFSZ at its default disposition.
//!
//! Exit 0 writes nothing to either stream. Each refusal is one message on standard error,
//! opened by `macro_closure: `, and exit 1; the message of a failed preprocessor ends with the
//! last 2,000 characters of the preprocessor's standard error, line feeds included. A refusal
//! ahead of the write leaves the output path as it stood.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsString, c_int};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::process::{Command, Stdio};
use std::string::{String, ToString};
use std::vec::Vec;
use std::{format, thread};

include!("pattern.rs");

/// The most bytes `read_both` discards from a pipe past its bound.
const DRAIN: u64 = 1 << 32;
const POLLIN: i16 = 1;
const SIGXFSZ: c_int = 25;
const SIG_DFL: usize = 0;
const SIG_ERR: usize = usize::MAX;

/// The record `poll` reads and writes for one descriptor, in the layout of `struct pollfd`.
#[repr(C)]
struct PollFd {
    fd: c_int,
    events: i16,
    revents: i16,
}

unsafe extern "C" {
    fn signal(signal: c_int, handler: usize) -> usize;
    fn poll(fds: *mut PollFd, count: u64, timeout: c_int) -> c_int;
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
    let mut command = Command::new(program);
    command
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // SAFETY: `SIG_DFL` selects the kernel's default action for SIGXFSZ.
    let inherited = unsafe { signal(SIGXFSZ, SIG_DFL) };
    let spawned = match inherited {
        SIG_ERR => Err(io::Error::last_os_error()),
        _ => command.spawn(),
    };
    // SAFETY: the guard excludes `SIG_ERR`, so `inherited` is a disposition `signal` returned
    // for SIGXFSZ and a valid one to pass back to it.
    let restored = (inherited != SIG_ERR).then(|| unsafe { signal(SIGXFSZ, inherited) });
    let unrestored = (restored == Some(SIG_ERR)).then(io::Error::last_os_error);
    let mut child = spawned.map_err(|error| {
        let program = one_line(&shown(program));
        format!("cannot start the preprocessor {program}: {error}")
    })?;
    let (stdin, stdout, stderr) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    let pipes = [
        stdout.map(|pipe| File::from(OwnedFd::from(pipe))),
        stderr.map(|pipe| File::from(OwnedFd::from(pipe))),
    ];
    // `feed` writes on its own thread while `read_both` polls `stdout` and `stderr`, so a child
    // that fills one pipe before it drains another makes progress. `feed` and `read_both` drop
    // their pipes before `child.wait()`.
    let (fed, [stdout, stderr]) = thread::scope(|scope| {
        let fed = thread::Builder::new().spawn_scoped(scope, move || feed(stdin, input));
        let read = read_both(pipes, limit);
        (joined(fed), read)
    });
    // `preprocessed` reaps the child even when pipe I/O fails.
    let status = child.wait();
    fed?;
    let named = |text: Result<String, String>, name: &str| {
        text.map_err(|reason| format!("cannot read the preprocessor's {name}: {reason}"))
    };
    let (stdout, stderr) = (
        named(stdout, "standard output")?,
        named(stderr, "standard error")?,
    );
    let status = status.map_err(|error| format!("cannot wait for the preprocessor: {error}"))?;
    if let Some(error) = unrestored {
        return Err(format!(
            "cannot restore the disposition of SIGXFSZ: {error}"
        ));
    }
    if !status.success() {
        let count = stderr.chars().count();
        let tail: String = stderr.chars().skip(count.saturating_sub(2000)).collect();
        return Err(format!("the preprocessor failed: {tail}"));
    }
    Ok(stdout)
}

/// A thread that failed to start has dropped its closure, and with it the pipe the closure held.
fn joined<T>(
    thread: io::Result<thread::ScopedJoinHandle<'_, Result<T, String>>>,
) -> Result<T, String> {
    let thread = thread.map_err(|error| format!("cannot start a thread: {error}"))?;
    let panicked = |_| Err("a thread of the preprocessor's run panicked".into());
    thread.join().unwrap_or_else(panicked)
}

/// `feed` returns `Ok(())` on `BrokenPipe`, so `preprocessed` can check `stdout`, `stderr`, and
/// the child's exit status.
pub fn feed(stdin: Option<impl Write>, input: &[u8]) -> Result<(), String> {
    let mut stdin = stdin.ok_or("cannot write to the preprocessor: its input is no pipe")?;
    match stdin.write_all(input) {
        Err(error) if error.kind() != io::ErrorKind::BrokenPipe => {
            Err(format!("cannot write to the preprocessor: {error}"))
        }
        _ => Ok(()),
    }
}

/// Reads both pipes to their ends through `poll` and keeps up to `limit + 1` bytes of each for
/// `read_text`. `read_both` closes both pipes on a read or poll error other than
/// `Interrupted`, or when either pipe's byte count exceeds `limit.saturating_add(DRAIN)`.
pub fn read_both<P: Read + AsRawFd>(
    pipes: [Option<P>; 2],
    limit: u64,
) -> [Result<String, String>; 2] {
    let mut kept = pipes.each_ref().map(|pipe| match pipe {
        Some(_) => Ok(Vec::new()),
        None => Err("it is no pipe".to_string()),
    });
    let (mut open, mut seen, mut buffer) = (pipes, [0u64; 2], [0u8; 1 << 16]);
    let keep = usize::try_from(limit.saturating_add(1)).unwrap_or(usize::MAX);
    while open.iter().any(Option::is_some) {
        let mut fds = open.each_ref().map(|pipe| PollFd {
            fd: pipe.as_ref().map_or(-1, AsRawFd::as_raw_fd),
            events: POLLIN,
            revents: 0,
        });
        // SAFETY: `fds` is an array of two `PollFd` records that outlives the call, and the count
        // passed is 2.
        if unsafe { poll(fds.as_mut_ptr(), 2, -1) } < 0 {
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                kept = [0, 1].map(|_| Err(error.to_string()));
                break;
            }
        }
        let mut closing = false;
        for at in 0..2 {
            let Some(pipe) = open[at].as_mut().filter(|_| fds[at].revents != 0) else {
                continue;
            };
            match pipe.read(&mut buffer) {
                Ok(0) => open[at] = None,
                Ok(count) => {
                    seen[at] = seen[at].saturating_add(u64::try_from(count).unwrap_or(u64::MAX));
                    if let Ok(bytes) = &mut kept[at] {
                        let room = keep.saturating_sub(bytes.len());
                        bytes.extend_from_slice(&buffer[..count.min(room)]);
                    }
                    closing |= seen[at] > limit.saturating_add(DRAIN);
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => {
                    if seen[at] <= limit {
                        kept[at] = Err(error.to_string());
                    }
                    closing = true;
                }
            }
        }
        if closing {
            open = [None, None];
        }
    }
    kept.map(|kept| kept.and_then(|bytes| read_text(&bytes[..], limit)))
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
