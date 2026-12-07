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
//! the kept definitions cannot replay. If a line that opens with `#` holds a name or a number
//! that continues outside ASCII, `macro_closure` reports
//! `<file>: line <n>: a name or a number continues outside ASCII` ahead of the preprocessor.
//!
//! Exit 0 writes nothing to either stream. Each refusal is one message on standard error,
//! opened by `macro_closure: `, and exit 1; the message of a failed preprocessor ends with the
//! last 2,000 characters of the preprocessor's standard error, line feeds included. A refusal
//! ahead of the write leaves the output path as it stood.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Read, Write};
use std::process::{Command, Stdio};
use std::string::{String, ToString};
use std::vec::Vec;
use std::{format, thread};

include!("pattern.rs");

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
        .and_then(|file| read_text(file, limit))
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
    let roots = lines
        .iter()
        .filter_map(|line| pragma(line))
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
    let mut child = Command::new(program)
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| {
            let program = one_line(&shown(program));
            format!("cannot start the preprocessor {program}: {error}")
        })?;
    let (stdin, stdout, stderr) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    // `feed` writes on its own thread while two threads read `stdout` and `stderr`, so a
    // child that fills one pipe before it drains another makes progress. Each closure owns
    // its pipe and drops it on return, ahead of `child.wait()`.
    let (fed, stdout, stderr) = thread::scope(|scope| {
        let fed = thread::Builder::new().spawn_scoped(scope, move || feed(stdin, input));
        let stderr = thread::Builder::new()
            .spawn_scoped(scope, move || stream(stderr, "standard error", limit));
        let stdout = stream(stdout, "standard output", limit);
        (joined(fed), stdout, joined(stderr))
    });
    // `preprocessed` reaps the child even when pipe I/O fails.
    let status = child
        .wait()
        .map_err(|error| format!("cannot wait for the preprocessor: {error}"))?;
    fed?;
    let (stdout, stderr) = (stdout?, stderr?);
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

fn stream(pipe: Option<impl Read>, name: &str, limit: u64) -> Result<String, String> {
    let text = pipe
        .ok_or_else(|| "it is no pipe".to_string())
        .and_then(|mut pipe| {
            let text = read_text(&mut pipe, limit);
            if text.is_err() {
                let _ = io::copy(&mut pipe, &mut io::sink());
            }
            text
        });
    text.map_err(|reason| format!("cannot read the preprocessor's {name}: {reason}"))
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

fn continues_outside(line: &str) -> bool {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    if let Some(rest) = line.strip_prefix("# ") {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0 || outside(rest) {
            return outside(&rest[digits..]);
        }
    }
    let named = |(at, c): (usize, char)| word(c) && outside(&line[at + 1..]);
    line.starts_with('#') && line.char_indices().any(named)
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
