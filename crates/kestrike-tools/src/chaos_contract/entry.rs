//! The validator checks its arguments and runs the contract checks in order. It writes findings, a
//! claim, or a refusal and returns the corresponding exit status.

use std::ffi::{CString, OsStr, OsString};
use std::io::Write;
use std::os::unix::ffi::OsStrExt as _;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, Reads, any, integer};
use crate::chaos_contract::checker::given;
use crate::chaos_contract::locale::{self, Handler};
use crate::chaos_contract::project::claim;
use crate::chaos_contract::python_text;
use crate::chaos_contract::reads::{ARGUMENT_LINKS, Refusal, load, read_text, resolved, text_of};
use crate::chaos_contract::streams::{ABSENT, CHUNK, Standard, Streams};
use crate::chaos_contract::{Arguments, Checker};
use crate::classes::compiled;
use crate::environ::{Environ, get};
use crate::json::{Object, Text, Value};
use crate::ownership;
use crate::paths::pure_os;
use crate::python::repr_3_9;
use crate::text::text;

static COMMIT: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"\A(?:[0-9a-f]{40}|[0-9a-f]{64})\n?\z"));

const fn optional(names: &'static [&'static str]) -> Opt {
    Opt {
        names,
        kind: Kind::Value {
            required: false,
            check: any,
        },
    }
}

const OPTIONS: [Opt; 10] = [
    Opt {
        names: &["-h", "--help"],
        kind: Kind::Help,
    },
    optional(&["--root"]),
    optional(&["--project"]),
    optional(&["--receipts"]),
    optional(&["--build"]),
    optional(&["--freeze-commit"]),
    optional(&["--frozen"]),
    Opt {
        names: &["--claim"],
        kind: Kind::Flag,
    },
    optional(&["--check-claim"]),
    Opt {
        names: &["ledger"],
        kind: Kind::Positional,
    },
];

const EXCLUSIVE: [[&str; 2]; 2] = [
    ["--freeze-commit", "--frozen"],
    ["--claim", "--check-claim"],
];

/// `usage` keeps each option group on one line.
const PARTS: [&str; 7] = [
    "[-h]",
    "[--root ROOT]",
    "[--project PROJECT]",
    "[--receipts RECEIPTS]",
    "[--build BUILD]",
    "[--freeze-commit FULL-ID | --frozen FROZEN]",
    "[--claim | --check-claim FILE]",
];

const DESCRIPTION: &str = "Validate a chaos campaign contract and render its readiness claim.";

/// The help's sections behind the positional arguments: each title with its rows, an option's
/// invocation and its help text.
const SECTIONS: [(&str, &[(&str, &str)]); 3] = [
    (
        "optional arguments",
        &[
            ("-h, --help", "show this help message and exit"),
            (
                "--root ROOT",
                "repository root: check judge scripts, receipt digests and frozen paths against the tree",
            ),
            ("--project PROJECT", "chaos/project.yaml"),
            (
                "--receipts RECEIPTS",
                "directory of judge and probe receipts: check every status against them",
            ),
            (
                "--build BUILD",
                "full digest of the build now on the copy, as the harness records it: a status about another \
                 build is a finding",
            ),
        ],
    ),
    (
        "freeze",
        &[
            (
                "--freeze-commit FULL-ID",
                "compare rows and frozen paths with this commit, which the owner names by its full id",
            ),
            (
                "--frozen FROZEN",
                "compare rows with a saved copy of the frozen ledger",
            ),
        ],
    ),
    (
        "claim",
        &[
            ("--claim", "print READINESS.md for a valid contract"),
            (
                "--check-claim FILE",
                "report a READINESS.md that differs from what --claim prints",
            ),
        ],
    ),
];

/// The length of the usage's prefix, `usage: `.
const PREFIX: i64 = 7;

fn length(text: &str) -> i64 {
    i64::try_from(text.chars().count()).unwrap_or(i64::MAX)
}

fn spaces(count: i64) -> String {
    " ".repeat(usize::try_from(count).unwrap_or(0))
}

/// `width` gives the columns that `COLUMNS` specifies in `environ`, capped at `i64::MAX`,
/// minus 2. If `environ` lacks `COLUMNS`, [`integer`] rejects its value, or its value is below 1,
/// the columns are those of `terminal`, or 80 for `None`.
fn width(environ: &Environ, terminal: Option<u16>) -> i64 {
    let columns = get(environ, "COLUMNS")
        .and_then(|value| integer(&locale::decode(value)).ok())
        .map(|columns| columns.to_string())
        .filter(|digits| !digits.starts_with('-') && digits.bytes().any(|digit| digit != b'0'))
        .map_or_else(
            || terminal.map_or(80, i64::from),
            |digits| digits.parse::<i64>().unwrap_or(i64::MAX),
        );
    columns.saturating_sub(2)
}

/// `lines` fills lines of at most `width` columns with `parts`, each line behind `indent` spaces;
/// a part wider than the line stands alone. With `opened`, the first line stands behind a prefix
/// of that length in place of its indent.
fn lines(parts: &[&str], indent: i64, opened: Option<i64>, width: i64) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line: Vec<&str> = Vec::new();
    let mut used = opened.unwrap_or(indent).saturating_sub(1);
    let mut margin = if opened.is_some() { 0 } else { indent };
    for &part in parts {
        if used.saturating_add(1).saturating_add(length(part)) > width && !line.is_empty() {
            lines.push(format!("{}{}", spaces(margin), line.join(" ")));
            line.clear();
            used = indent.saturating_sub(1);
            margin = indent;
        }
        line.push(part);
        used = used.saturating_add(length(part)).saturating_add(1);
    }
    if !line.is_empty() {
        lines.push(format!("{}{}", spaces(margin), line.join(" ")));
    }
    lines
}

/// `usage` gives the usage of `prog` as Python 3.9's `argparse` wraps it at `width` columns,
/// without its final newline.
fn usage(prog: &str, width: i64) -> String {
    let whole = format!("{prog} {} ledger", PARTS.join(" "));
    if PREFIX.saturating_add(length(&whole)) <= width {
        return format!("usage: {whole}");
    }
    let opened = PREFIX.saturating_add(length(prog));
    let wrapped = if opened.saturating_mul(4) <= width.saturating_mul(3) {
        let indent = opened.saturating_add(1);
        let mut first = vec![prog];
        first.extend(PARTS);
        let mut wrapped = lines(&first, indent, Some(PREFIX), width);
        wrapped.extend(lines(&["ledger"], indent, None, width));
        wrapped
    } else {
        let mut all = PARTS.to_vec();
        all.push("ledger");
        let mut wrapped = lines(&all, PREFIX, None, width);
        if wrapped.len() > 1 {
            wrapped = lines(&PARTS, PREFIX, None, width);
            wrapped.extend(lines(&["ledger"], PREFIX, None, width));
        }
        wrapped.insert(0, prog.to_owned());
        wrapped
    };
    format!("usage: {}", wrapped.join("\n"))
}

/// `wrapped` breaks `text`, ASCII words with one space between them, into lines of at most
/// `width` bytes. The wrapper moves a word to the next line if the word fits there
/// but exceeds the remaining space. It splits longer words at the line boundary.
fn wrapped(text: &str, width: usize) -> Vec<String> {
    let mut chunks: Vec<&str> = Vec::new();
    for (at, word) in text.split(' ').enumerate() {
        if at > 0 {
            chunks.push(" ");
        }
        chunks.push(word);
    }
    chunks.reverse();
    let mut lines: Vec<String> = Vec::new();
    while !chunks.is_empty() {
        let mut line: Vec<&str> = Vec::new();
        let mut used = 0_usize;
        if chunks.last() == Some(&" ") && !lines.is_empty() {
            chunks.pop();
        }
        while let Some(&chunk) = chunks.last() {
            if used.saturating_add(chunk.len()) > width {
                break;
            }
            used = used.saturating_add(chunk.len());
            line.push(chunk);
            chunks.pop();
        }
        if let Some(chunk) = chunks.last_mut()
            && chunk.len() > width
        {
            let (head, tail) = chunk.split_at(width.saturating_sub(used));
            line.push(head);
            *chunk = tail;
        }
        if line.last().is_some_and(|chunk| chunk.trim().is_empty()) {
            line.pop();
        }
        if !line.is_empty() {
            lines.push(line.concat());
        }
    }
    lines
}

/// `help` gives the help of the parser as Python 3.9's `argparse` formats it at `width` columns
/// behind `usage`.
fn help(usage: &str, width: i64) -> String {
    let position = (width.saturating_sub(20)).clamp(4, 24);
    let fill = |text: &str, indent: i64| {
        wrapped(
            text,
            usize::try_from(width.saturating_sub(indent).max(11)).unwrap_or(usize::MAX),
        )
    };
    let mut help = format!(
        "{usage}\n\n{}\n\npositional arguments:\n  ledger\n",
        fill(DESCRIPTION, 0).join("\n")
    );
    for (title, rows) in SECTIONS {
        help.push_str(&format!("\n{title}:\n"));
        for (invocation, text) in rows {
            let pad = position
                .saturating_sub(4)
                .saturating_sub(length(invocation));
            let mut opening = if pad >= 0 {
                format!("  {invocation}{}  ", spaces(pad))
            } else {
                format!("  {invocation}\n{}", spaces(position))
            };
            for line in fill(text, position) {
                help.push_str(&opening);
                help.push_str(&line);
                help.push('\n');
                opening = spaces(position);
            }
        }
    }
    help
}

/// `long_name` gives the option of `OPTIONS` that `word` names in full or by a unique prefix, and
/// whether `word` holds its value behind `=`.
fn long_name(word: &[u8]) -> Option<(&'static str, bool)> {
    let (name, attached) = match word.iter().position(|&byte| byte == b'=') {
        Some(at) => (&word[..at], true),
        None => (word, false),
    };
    let longs = OPTIONS
        .iter()
        .flat_map(|option| option.names.iter().copied())
        .filter(|name| name.starts_with("--"));
    let matching: Vec<&'static str> = longs
        .filter(|long| long.as_bytes().starts_with(name))
        .collect();
    match matching.as_slice() {
        [one] => Some((one, attached)),
        _ => matching
            .iter()
            .find(|long| long.as_bytes() == name)
            .map(|long| (*long, attached)),
    }
}

/// `conflict` gives the index in `args` of the second option of an [`EXCLUSIVE`] pair, in
/// command-line order, with that option and the first.
fn conflict(args: &[OsString]) -> Option<(usize, &'static str, &'static str)> {
    let mut seen: Vec<&'static str> = Vec::new();
    let mut words = args.iter().enumerate();
    while let Some((at, word)) = words.next() {
        let bytes = word.as_bytes();
        if bytes == b"--" {
            break;
        }
        let Some((name, attached)) = bytes.starts_with(b"--").then(|| long_name(bytes)).flatten()
        else {
            continue;
        };
        if let Some(pair) = EXCLUSIVE.iter().find(|pair| pair.contains(&name))
            && let Some(first) = pair
                .iter()
                .find(|other| **other != name && seen.contains(other))
        {
            return Some((at, name, first));
        }
        seen.push(name);
        if !attached && !matches!(name, "--claim" | "--help") {
            words.next();
        }
    }
    None
}

/// `validate` returns the checker and, when `args.project` is nonempty, the text of the project file
/// that [`Checker::project`] read.
///
/// # Errors
///
/// `validate` stops at the first [`Refusal`] of a check.
pub fn validate(
    args: Arguments,
    doc: Object,
    environ: &Environ,
) -> Result<(Checker, Option<Text>), Refusal> {
    let mut checker = Checker::new(doc, args);
    checker.shape();
    checker.fences();
    checker.invariant_rows()?;
    checker.scenario_rows()?;
    checker.excluded();
    let project = if given(&checker.args.project).is_some() {
        Some(checker.project()?)
    } else {
        None
    };
    if given(&checker.args.receipts).is_some() {
        checker.receipts()?;
    }
    if given(&checker.args.frozen).is_some() || given(&checker.args.freeze_commit).is_some() {
        checker.freeze(environ)?;
    }
    Ok((checker, project))
}

/// `installed` holds where the C library builds a locale object for `name`. The query leaves the
/// process's own locale as it is.
fn installed(name: &OsStr) -> bool {
    let Ok(name) = CString::new(name.as_bytes()) else {
        return false;
    };
    // SAFETY: `newlocale` reads the NUL-terminated `name`, which lives through the call, and takes
    // a null base. A locale object it returns is freed once, here, and used nowhere else.
    unsafe {
        let locale = libc::newlocale(libc::LC_CTYPE_MASK, name.as_ptr(), std::ptr::null_mut());
        if locale.is_null() {
            return false;
        }
        libc::freelocale(locale);
    }
    true
}

/// `settled` is Python 3.9's choice for standard output under the locale `name`: `true`, the
/// `surrogateescape` handler, with no name, with `C`, `POSIX`, `C.UTF-8`, `C.utf8` or `UTF-8`, and
/// with a name the host has no locale for, under which Python stays in the C locale; `false`, the
/// strict handler, for every other installed name.
fn settled(name: Option<&OsStr>, installed: impl Fn(&OsStr) -> bool) -> bool {
    name.is_none_or(|name| {
        let known = ["C", "POSIX", "C.UTF-8", "C.utf8", "UTF-8"];
        known
            .iter()
            .any(|known| name.as_bytes() == known.as_bytes())
            || !installed(name)
    })
}

fn escapes(environ: &Environ) -> bool {
    let locale = ["LC_ALL", "LC_CTYPE", "LANG"]
        .iter()
        .filter_map(|name| get(environ, name))
        .find(|value| !value.is_empty());
    settled(locale.map(OsString::as_os_str), installed)
}

/// `handler` is the handler of `sys.stdout` under the locale of `environ`.
fn handler(environ: &Environ) -> Handler {
    if escapes(environ) {
        Handler::Escape
    } else {
        Handler::Strict
    }
}

/// # Errors
///
/// `encoded` returns a `decided nothing` refusal when [`locale::encode`] raises
/// `UnicodeEncodeError`.
fn encoded(path: &Text) -> Result<OsString, Refusal> {
    locale::encode(path).map_err(|raised| Refusal::raised_by(&raised))
}

fn inside_root(root: &Path, path: &Text) -> Result<bool, Refusal> {
    let name = encoded(path)?;
    let found = resolved(Path::new(&name), ARGUMENT_LINKS)?;
    Ok(found != root && found.starts_with(root))
}

/// `rendered` reads the project file again and renders the claim from its text.
///
/// # Errors
///
/// `rendered` returns the `decided nothing` refusal for a failed read of the project file and the
/// refusals of [`claim`].
fn rendered(checker: &Checker) -> Result<Text, Refusal> {
    let project = checker.args.project.clone().unwrap_or_default();
    let source = text_of(&project).map_err(|raised| Refusal::raised_by(&raised))?;
    claim(&Text::from(source), checker.doc(), checker.summaries())
}

/// `read` reports an [`EXCLUSIVE`] conflict at the second option. An ambiguous option anywhere
/// before `--` delegates the full command line to `reader.parse`. Otherwise, earlier help takes
/// precedence, as does an earlier refusal for which `late` returns `false`. The second option's
/// own missing value or ignored explicit argument also takes precedence.
fn read(reader: &Reader, args: &[OsString], late: impl Fn(&str) -> bool) -> Parsed {
    let options = args.iter().take_while(|arg| arg.as_bytes() != b"--");
    let ambiguous = options.clone().any(|arg| reader.reads(arg).is_err());
    let Some((at, second, first)) = conflict(args).filter(|_| !ambiguous) else {
        return reader.parse(args);
    };
    match reader.parse(&args[..at]) {
        Parsed::Help(text) => return Parsed::Help(text),
        Parsed::Refused { code, text } if !late(&text) => {
            return Parsed::Refused { code, text };
        }
        Parsed::Refused { .. } | Parsed::Run(_) => {}
    }
    let attached = args[at].as_bytes().contains(&b'=');
    let follows = args
        .get(at.saturating_add(1))
        .is_some_and(|next| reader.reads(next) == Ok(Reads::Value));
    let own = if second == "--claim" {
        attached
    } else {
        !attached && !follows
    };
    if own {
        return reader.parse(args);
    }
    reader.refuse(format!(
        "argument {second}: not allowed with argument {first}"
    ))
}

/// For ignored explicit arguments to `-h/--help` and `--claim`, `quoted` replaces only non-ASCII
/// characters that Python 3.9's `repr` escapes with their escape sequences. `quoted` preserves
/// all other text.
fn quoted(message: &str) -> String {
    let Some((head, value)) = message.split_once(": ignored explicit argument ") else {
        return message.to_owned();
    };
    if !["argument -h/--help", "argument --claim"].contains(&head) {
        return message.to_owned();
    }
    let mut escaped = format!("{head}: ignored explicit argument ");
    for letter in value.chars() {
        let alone = repr_3_9(&Value::String(Text::from(letter.to_string())));
        match alone.strip_prefix("'\\").filter(|_| !letter.is_ascii()) {
            Some(escape) => {
                escaped.push('\\');
                escaped.push_str(escape.strip_suffix('\'').unwrap_or(escape));
            }
            None => escaped.push(letter),
        }
    }
    escaped
}

/// `indexes` returns `true` if the first help option in `args` before `--` is `-h=`.
fn indexes(args: &[OsString]) -> bool {
    args.iter()
        .map(|arg| arg.as_bytes())
        .take_while(|arg| *arg != b"--")
        .find(|arg| {
            (arg.starts_with(b"-h"))
                || (arg.starts_with(b"--")
                    && long_name(arg).is_some_and(|(name, _)| name == "--help"))
        })
        .is_some_and(|arg| arg == b"-h=")
}

/// `run` calls [`run_on`] with `terminal` set to `None`, so [`width`] uses the `COLUMNS` of
/// `environ`, or 80 columns.
pub fn run(
    prog: &str,
    args: &[OsString],
    environ: &Environ,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    run_on(prog, args, environ, None, out, err)
}

/// `run_on` is [`run_with`] on streams that are both open, with a buffer of [`CHUNK`] bytes on
/// standard output. `run_on` passes `terminal` through to [`run_with`] for width selection.
pub fn run_on(
    prog: &str,
    args: &[OsString],
    environ: &Environ,
    terminal: Option<u16>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let streams = Streams {
        out: Some(out),
        err: Some(err),
        block: CHUNK,
        lines: false,
    };
    run_with(prog, args, environ, terminal, streams)
}

/// `run_with` uses `prog` in usage text and parser errors. It wraps the usage and the help for the
/// `COLUMNS` of `environ` where that is a positive integer. Otherwise it wraps them for `terminal`,
/// the columns the terminal on standard output reports, used as given even where they are 0, as
/// the script does under Python 3.9, and for 80 columns where `terminal` is `None`. It returns 0
/// after writing help to standard output, before reading the ledger, and for a
/// contract with zero findings, with the claim on standard output under `--claim`; 1 with the
/// findings on standard output, or on standard error under `--claim`; 2 for a refused command line
/// and for a refusal whose line opens with `validate_contract: ` on standard error; and 120 for a
/// failure of `write_all` or `flush` on standard error or a failure of the final standard-output
/// flush, which `run_with` names on standard error. Where a stream of `streams` is `None`, the
/// help goes to standard error, a refusal to standard output, and a write the script makes through
/// the absent stream is the refusal of an `AttributeError`.
///
/// For status 0 or 1, `run_with` flushes standard output twice. If the first flush fails,
/// `run_with` drops text longer than the free space of the buffer of `streams.block` bytes and
/// shorter than [`CHUNK`], with the status unchanged and no line on standard error, as the
/// script's interpreter does. With `streams.lines` set, each write of a text that holds a line
/// feed or a carriage return flushes at once, and a failed flush there is the write's refusal.
///
/// `environ` selects the handler of standard output alone. The codec that decodes the arguments
/// and `COLUMNS` and encodes paths and both streams is [`locale::process`]: UTF-8 unless
/// [`locale::set`] ran earlier in the process, whatever `environ` names.
pub fn run_with(
    prog: &str,
    args: &[OsString],
    environ: &Environ,
    terminal: Option<u16>,
    streams: Streams<'_>,
) -> u8 {
    let mut standard = Standard::new(streams).handled(handler(environ));
    let code = started(prog, args, environ, terminal, &mut standard);
    standard.finish(code)
}

/// `started` returns the exit status before the final flush.
fn started(
    prog: &str,
    args: &[OsString],
    environ: &Environ,
    terminal: Option<u16>,
    standard: &mut Standard<'_>,
) -> u8 {
    let width = width(environ, terminal);
    let usage = usage(prog, width);
    let help = help(&usage, width);
    let reader = Reader::new(prog, &usage, &help, Prefixes::Select, &OPTIONS);
    let lead = format!("{usage}\n{prog}: error: ");
    let late = |text: &str| {
        text.strip_prefix(lead.as_str()).is_some_and(|message| {
            message.starts_with("the following arguments are required")
                || message.starts_with("unrecognized arguments")
        })
    };
    // The reader expects UTF-8 with `surrogateescape`, so it receives each argument as the UTF-8
    // form of the text `locale::argument` decodes it to; where `to_os()` returns `None`,
    // `started` passes the original argument.
    let decoded: Vec<Text> = args.iter().map(|arg| locale::argument(arg)).collect();
    let bridged: Vec<OsString> = decoded
        .iter()
        .zip(args)
        .map(|(text, arg)| text.to_os().unwrap_or_else(|| arg.clone()))
        .collect();
    let args = bridged.as_slice();
    let values = match read(&reader, args, late) {
        Parsed::Help(text) => {
            let shown = if standard.closed() {
                standard.say(text.as_bytes(), 0)
            } else {
                standard.put(text.as_bytes()).map(|()| 0)
            };
            return shown.unwrap_or_else(|refusal| standard.refuse(&refusal));
        }
        Parsed::Refused { code, text } => {
            let message = text.strip_prefix(lead.as_str());
            let text = match message {
                Some("argument -h/--help: ignored explicit argument ''\n") if indexes(args) => {
                    let refusal =
                        Refusal::failed(Text::from("IndexError: string index out of range"));
                    return standard.refuse(&refusal);
                }
                Some(message) => format!("{lead}{}", quoted(message)),
                None => text,
            };
            return refused(standard, &format!("{usage}\n"), &text, code);
        }
        Parsed::Run(values) => values,
    };
    // A value the reader returns is a whole argument or the part of a `--name=value` argument
    // behind its first `=`. `spelled` prefers the first whole-argument match, even if an
    // attached match appears earlier. For an attached match, it returns only the decoded suffix
    // after the first `=`. Two escaped bytes that spell a UTF-8 sequence so stay two escapes.
    // `spelled` decodes unmatched values as UTF-8.
    let spelled = |value: &OsStr| -> Text {
        let attached = |word: &OsString| {
            let word = word.as_bytes();
            let at = word.iter().position(|&byte| byte == b'=');
            word.starts_with(b"--")
                && at.is_some_and(|at| word[at.saturating_add(1)..] == *value.as_bytes())
        };
        let whole = bridged.iter().position(|word| word.as_os_str() == value);
        match (whole, bridged.iter().position(attached)) {
            (Some(at), _) => decoded[at].clone(),
            (None, Some(at)) => decoded[at].partition(b'=').1,
            (None, None) => Text::from_os(value),
        }
    };
    let text_of = |name: &str| values.get(name).map(spelled);
    let option = |name: &str| {
        values
            .get(name)
            .filter(|value| value.as_bytes() != b"--")
            .map(spelled)
    };
    let args = Arguments {
        ledger: text_of("ledger"),
        root: option("--root"),
        project: option("--project"),
        receipts: option("--receipts"),
        build: option("--build"),
        freeze_commit: option("--freeze-commit"),
        frozen: option("--frozen"),
    };
    let shows_claim = values.flag("--claim");
    let check_claim = option("--check-claim");
    match checked(args, shows_claim, check_claim, environ, standard) {
        Ok(code) => code,
        Err(refusal) => standard.refuse(&refusal),
    }
}

/// `refused` writes the argument reader's refusal `text`. When `standard.say` fails, `refused`
/// sends only the `usage` prefix to `standard.put` if `text` starts with `usage`; otherwise it
/// passes all of `text` to `standard.print`. The script's reader writes the usage and the error
/// through `sys.stderr` in two writes. Where standard error is `None` it writes the usage through
/// `sys.stdout` and the error raises [`ABSENT`], which the script prints as its own refusal.
fn refused(standard: &mut Standard<'_>, usage: &str, text: &str, code: u8) -> u8 {
    let text = Text::from(text);
    match standard.tell(&text, code) {
        Ok(code) => code,
        Err(absent) if text.starts_with(&Text::from(usage)) => {
            let raised = standard.put(usage.as_bytes()).err().unwrap_or(absent);
            standard.refuse(&raised)
        }
        Err(_) => standard.print(&text, code),
    }
}

/// # Errors
///
/// `checked` returns the refusals of the argument checks, the ledger's read, the checks, the claim
/// file's read and the writes.
fn checked(
    args: Arguments,
    shows_claim: bool,
    check_claim: Option<Text>,
    environ: &Environ,
    standard: &mut Standard<'_>,
) -> Result<u8, Refusal> {
    let fatal = |words: &str| Err(Refusal::fatal(Text::from(words)));
    if given(&args.freeze_commit).is_some()
        && !(given(&args.root).is_some() && given(&args.project).is_some())
    {
        return fatal(
            "--freeze-commit needs --root and --project: the frozen paths are read from the project file",
        );
    }
    if given(&args.freeze_commit).is_some_and(|commit| {
        !commit
            .to_str()
            .is_some_and(|commit| COMMIT.is_match(commit))
    }) {
        return fatal(
            "--freeze-commit takes the full id of the freeze commit, 40 or 64 hexadecimal digits: a tag, a branch \
             and a short id can each come to name another commit",
        );
    }
    if (shows_claim || given(&check_claim).is_some()) && given(&args.project).is_none() {
        return fatal(
            "a claim needs --project: it prints the differences from production and the trusted base",
        );
    }
    if let Some(receipts) = given(&args.receipts) {
        let directory = match locale::encode(receipts).ok() {
            Some(name) => ownership::is_dir(Path::new(OsStr::from_bytes(&pure_os(
                name.as_bytes(),
            ))))
            .map_err(|error| {
                Refusal::raised_by(&python_text::system_at(error.error(), error.path()))
            })?,
            None => false,
        };
        if !directory {
            return Err(Refusal::fatal(text!(
                "--receipts must name a directory: ",
                receipts
            )));
        }
    }
    if let Some(root) = given(&args.root) {
        let name = encoded(root)?;
        let root = resolved(Path::new(&name), ARGUMENT_LINKS)?;
        for (label, path) in [("the ledger", &args.ledger), ("--project", &args.project)] {
            if let Some(path) = given(path)
                && !inside_root(&root, path)?
            {
                return Err(Refusal::fatal(text!(
                    label,
                    " must be a file inside --root: ",
                    path
                )));
            }
        }
        if let Some(receipts) = given(&args.receipts)
            && !inside_root(&root, receipts)?
        {
            return Err(Refusal::fatal(text!(
                "--receipts must name a directory inside --root, reached through no link that leaves it: ",
                receipts
            )));
        }
    }
    let (doc, _) = load(&args.ledger.clone().unwrap_or_default())?;
    let (mut checker, _) = validate(args, doc, environ)?;
    if let (true, Some(path)) = (checker.findings().is_empty(), given(&check_claim)) {
        let found = read_text(path)?;
        if found != rendered(&checker)? {
            let detail = text!(path, " differs from the claim this contract renders");
            checker.add(Some(&Text::from("claim")), "stale-claim", detail);
        }
    }
    if !checker.findings().is_empty() {
        let lines: String = checker
            .findings()
            .iter()
            .map(|line| format!("{line}\n"))
            .collect();
        let lines = Text::from(lines);
        let code = if shows_claim {
            standard.tell(&lines, 1)?
        } else {
            standard.write(&lines).map(|()| 1)?
        };
        return Ok(code);
    }
    if shows_claim {
        if standard.closed() {
            return Err(Refusal::failed(Text::from(ABSENT)));
        }
        let rendered = rendered(&checker)?;
        standard.write(&rendered)?;
    }
    Ok(0)
}

#[cfg(test)]
#[path = "entry_tests.rs"]
mod tests;
