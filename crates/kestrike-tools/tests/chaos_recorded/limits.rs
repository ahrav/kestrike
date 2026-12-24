//! For each eligible row of `judges_limit_command_recorded.json`, the replay starts the built
//! judge tool
//! as `<binary> <tree> <tool> <arguments>` from the tree's top under an address space limit, and
//! compares standard output, standard error, the exit status and the receipt with what the
//! frozen script gave under the limit the row's `start` names in kibibytes.
//!
//! A shell sets the limit with `ulimit -v` and executes the tool in its own place, so the exit
//! status of a start is the tool's. When `ulimit -v` fails, the shell exits 125 and the replay
//! fails that start with the limit named.
//!
//! [`readelf`] reads the image's headers and its dynamic section through [`listed`], with
//! [`LIMIT`] as the deadline. When `listed` polls a running child and either the deadline has
//! elapsed or an output stream exceeds [`LISTED`] bytes, `listed` reports an error naming the
//! command.
//!
//! The tool's image holds address space the script never held, and its size follows the build's
//! profile and the tools the binary carries. The address space limit applies both to the initial
//! mapping at `execve` and to the pages that remain mapped. [`span`] counts the initial mapping
//! of a position-independent image: from the lowest segment's start rounded down to a page
//! boundary to the furthest segment's end rounded up to a page boundary. [`kept`] counts the
//! pages of the `LOAD` segments that remain mapped. The file's `tool_room` holds one entry for
//! each name of [`ARCHITECTURES`], and [`Room::of`] reads the entry `std::env::consts::ARCH`
//! names. An entry holds `base_kept_kib` and `base_span_kib`, the two sizes of the image the
//! rows were checked against on that architecture, and `headroom_kib`, all in kibibytes.
//! [`Room::limit`] adds the larger of the two signed size differences to the row's limit: the
//! built image's kept pages less `base_kept_kib`, and its span less `base_span_kib`. It rounds
//! the sum up to a multiple of the host page size. For each size, the moved limit preserves at
//! least the room above that size that the row had on the base image. [`Room::limit`] panics
//! where the span's difference exceeds the kept pages' difference by more than
//! [`SURPLUS_KIB`]: a start under that limit has the excess as added room above its kept pages.
//! The headroom case in `stage_forms.rs` runs the starts whose limits are closest to the
//! image's size with `headroom_kib` less and requires the classes they have under their limits.
//!
//! The script's interpreter sets its character-type locale at its start, and the C library maps
//! the host's locale archive for a locale it finds there. A row whose `start` names
//! `locale_archive` holds a result that rests on that mapping: the recorder's archive has the
//! size the member names. Such a row is eligible where the host's archive has that size.
//! Each other row starts under `LC_ALL=C`, or under a limit below the recorder's archive.
//! A row whose `start` names a `locale` is eligible where `locale -a` lists that locale.
//! A row whose `start` names neither is eligible on every host.
//!
//! Ahead of the start, the replay plants what a row's `start` names beside its limit: under
//! `named`, a file in the directory `in` whose name is the bytes of the hexadecimal `name`,
//! holding the bytes of `hex`; under `integers`, the member `member` at the front of the JSON
//! object in `path`, a list of `count` copies of the integer `value`; under `sources`, in the
//! directory `in`, one empty file for each name of `names` in each of `rounds` rounds, round by
//! round in the order of the names, with the round's number in six digits where a name holds
//! `%06d`.
//!
//! The last row of `judges_hasher_rows.json` records the script under a limit that refuses the
//! listing of the judge's directory. In the directory of the judges' sources, each `sources`
//! round creates one 255-byte name the build skips and two 240-byte names the build hashes.
//! The replay starts the tool on that tree under the row's limit, moved as the limits of
//! `judges_limit_command_recorded.json` are, and compares its streams, exit status and receipt
//! with the row's.
//!
//! A row whose `start` names `stdout` or `stderr` starts the tool with that stream `broken`, the
//! writing end of a pipe with no reader, `full`, the device `/dev/full`, or `closed`, a
//! descriptor absent at the start. Each other stream is a file beside the tree.
//!
//! The script's interpreter ends an exception that no handler catches with a traceback on
//! standard error and exit 1, or exit 120 where it cannot write the traceback. A traceback's
//! frame lines name the interpreter's own files and lines: each line that starts `  File "` and
//! the source line behind it. The replay takes the frame lines out of a recorded standard error
//! ([`unframed`]) and compares every other line with the tool's.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::Write as _;
use std::os::unix::ffi::OsStringExt as _;
use std::os::unix::process::ExitStatusExt as _;
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use kestrike_tools::json::{self, Object, Value};

use super::command::{ENVIRONMENT, TOOLS};
use super::contract_child::under;
use super::judges::{now, receipt};
use super::roots::{Capture, end, read, stream};
use super::support::{
    COMMIT, Document, Outcome, PYTHON, Part, Snapshot, Tree, array, document, items_of, object,
    snapshot, string, text_of, with_exit, with_text,
};
use crate::limit_support::Limit;
use crate::pre_push_checks::push::{alive, fresh, process_id};
use crate::scratch_support::{executable_on, scratch_root};
use crate::stand_in::executable;

const NAME: &str = "judges_limit_command_recorded.json";

/// The recorded file's text, which the case on its `tool_room` alters.
const TEXT: &str = include_str!("judges_limit_command_recorded.json");

/// The rows the frozen script gave with files planted beside the judge.
const HASHER: &str = include_str!("judges_hasher_rows.json");

/// The locale archive the C library maps on a host that holds one.
const ARCHIVE: &str = "/usr/lib/locale/locale-archive";

/// The replay treats a tool still running after 120 seconds as hung.
const LIMIT: Duration = Duration::from_secs(120);

/// The shell of a limited start exits with `REFUSED` when its `ulimit` step fails, and the replay
/// fails a limited start that returns `REFUSED`. The shell of an unlimited start executes the
/// tool directly, so the replay compares `REFUSED` as the tool's exit status.
const REFUSED: i32 = 125;

/// The count of the rows for which [`conditional`] gives `false`.
const UNCONDITIONAL: usize = 48;

/// The count of the rows for which [`conditional`] gives `true`.
const CONDITIONAL: usize = 13;

fn unhex(digits: &str) -> Vec<u8> {
    assert!(
        digits.len().is_multiple_of(2),
        "{digits:?} holds whole bytes"
    );
    let pair = |at: usize| u8::from_str_radix(&digits[at..at + 2], 16).expect("two digits");
    (0..digits.len()).step_by(2).map(pair).collect()
}

/// `planted` writes below the tree the files the row's `start` names under `named`, the
/// list its `integers` names and the files of each round its `sources` names.
///
/// # Panics
///
/// `planted` panics for a named file whose name is empty, is `.` or `..`, or holds a slash or
/// a NUL byte, so each file stands in the directory its `in` names, and for a name of `sources`
/// that fails `Tree::plain`, contains `/`, or lacks the literal `%06d`.
fn planted(tree: &Tree, row: &Object) {
    let start = row.get("start").and_then(object).expect("a row's start");
    for file in start.get("named").and_then(array).unwrap_or_default() {
        let file = object(file).expect("a named file is an object");
        let name = unhex(text_of(file, "name"));
        let inside = !name.is_empty()
            && name != b"."
            && name != b".."
            && !name.iter().any(|byte| matches!(byte, b'/' | 0));
        assert!(inside, "{name:?} names no entry of its directory");
        let name = OsString::from_vec(name);
        let path = tree.below(text_of(file, "in")).join(name);
        let mut made = File::create_new(&path).expect("a named file is made");
        made.write_all(&unhex(text_of(file, "hex")))
            .expect("a named file is written");
    }
    if let Some(grown) = start.get("integers").and_then(object) {
        let path = tree.below(text_of(grown, "path"));
        let old = fs::read(&path).expect("the grown document reads");
        let rest = old.strip_prefix(b"{").expect("the document is an object");
        let count: usize = match grown.get("count") {
            Some(Value::Integer(count)) => count.to_string().parse().expect("a count"),
            other => panic!("a count is a whole number: {other:?}"),
        };
        let value = match grown.get("value") {
            Some(Value::Integer(value)) => value.to_string(),
            other => panic!("a value is an integer: {other:?}"),
        };
        let mut text = format!("{{\"{}\":[", text_of(grown, "member")).into_bytes();
        for at in 0..count {
            if at > 0 {
                text.push(b',');
            }
            text.extend_from_slice(value.as_bytes());
        }
        text.extend_from_slice(b"],");
        text.extend_from_slice(rest);
        fs::write(&path, text).expect("the grown document is written");
    }
    if let Some(sources) = start.get("sources").and_then(object) {
        let folder = tree.below(text_of(sources, "in"));
        let rounds: usize = match sources.get("rounds") {
            Some(Value::Integer(rounds)) => rounds.to_string().parse().expect("a count of rounds"),
            other => panic!("rounds is a whole number: {other:?}"),
        };
        let names: Vec<&str> = items_of(sources, "names")
            .iter()
            .map(|name| string(name).expect("a planted name is text"))
            .collect();
        for name in &names {
            let single = Tree::plain(name) && !name.contains('/') && name.contains("%06d");
            assert!(single, "{name:?} names one entry for each round");
        }
        for round in 0..rounds {
            let number = format!("{round:06}");
            for name in &names {
                let path = folder.join(name.replace("%06d", &number));
                File::create_new(&path).expect("a planted source is made");
            }
        }
    }
}

/// `hasher_rows` gives the rows of [`HASHER`] whose `start` names `sources`.
///
/// # Panics
///
/// `hasher_rows` panics where [`HASHER`] fails `json::parse_unique`, is no object, or holds a
/// `commit` other than [`COMMIT`] or a `python` other than [`PYTHON`].
fn hasher_rows() -> Vec<Object> {
    let Ok(Value::Object(held)) = json::parse_unique(HASHER) else {
        panic!("judges_hasher_rows.json is a JSON object with each key once");
    };
    assert_eq!(held.get("commit").and_then(string), Some(COMMIT));
    assert_eq!(held.get("python").and_then(string), Some(PYTHON));
    let planted = |row: &&Object| {
        let start = row.get("start").and_then(object).expect("a row's start");
        start.get("sources").is_some()
    };
    let rows = items_of(&held, "rows").iter().filter_map(object);
    rows.filter(planted).cloned().collect()
}

fn tool_of(row: &Object) -> &'static str {
    let script = text_of(row, "tool");
    let found = TOOLS.iter().find(|(path, _)| *path == script);
    found.unwrap_or_else(|| panic!("{script} has no tool")).1
}

pub(super) fn whole(row: &Object, key: &str) -> Option<u64> {
    let start = row.get("start").and_then(object).expect("a row's start");
    match start.get(key)? {
        Value::Integer(count) => Some(count.to_string().parse().expect("a whole number")),
        other => panic!("{key} is a whole number: {other:?}"),
    }
}

/// `environment` gives the recorder's variables with the row's, a row's value taking the place
/// of the recorder's under the same name.
pub(super) fn environment(row: &Object) -> BTreeMap<OsString, OsString> {
    let mut environ: BTreeMap<OsString, OsString> = ENVIRONMENT
        .iter()
        .map(|(name, value)| (OsString::from(name), OsString::from(value)))
        .collect();
    let own = row.get("env").and_then(object);
    for (name, value) in own.into_iter().flat_map(Object::iter) {
        let value = string(value).expect("a variable's value is text");
        environ.insert(name.to_os().expect("a variable's name"), value.into());
    }
    environ
}

/// The two extents of a tool image that an address space limit applies to, in kibibytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Sizes {
    /// The pages that remain mapped after `execve`, as [`kept`] counts them.
    pub(super) kept_kib: u64,
    /// The span `execve` maps with the image's first segment, as [`span`] counts it.
    pub(super) span_kib: u64,
}

/// `Image` measures the initial `execve` mapping span and the pages retained by `LOAD` segments
/// at the host's page size.
pub(super) struct Image {
    /// The image's two extents at the host's page size.
    pub(super) sizes: Sizes,
    /// `page_kib` must be at least 1.
    pub(super) page_kib: u64,
}

impl Image {
    /// `execve` maps the whole span with the image's first segment.
    pub(super) fn outsized(&self, limit_kib: u64) -> bool {
        self.sizes.span_kib > limit_kib
    }

    /// # Errors
    ///
    /// `read` returns `Err` if any requirement below fails. The listing must contain exactly one
    /// `Elf file type is ` line whose suffix starts with `DYN `, and at least one `LOAD` line.
    /// Each `LOAD` line must give the segment start, file size, and memory size as `0x`-prefixed
    /// hexadecimal `u64` values in fields 3, 5, and 6, respectively. Each segment starts at or
    /// above the end of the segment before it and holds at most as many file bytes as memory,
    /// and the first holds file bytes. `page` is a whole number of kibibytes above zero.
    /// `release` must consist entirely of non-control characters, and `empty_page(release)` must
    /// return `Some`. Each segment's start plus its memory size must fit in `u64`. `kept` and
    /// `span` must each return `Some`.
    fn read(listing: &str, page: u64, release: &str) -> Result<Self, String> {
        let kinds: Vec<&str> = listing
            .lines()
            .filter_map(|line| line.strip_prefix("Elf file type is "))
            .collect();
        if !matches!(kinds.as_slice(), [kind] if kind.starts_with("DYN ")) {
            return Err(format!(
                "the listing names the file types {kinds:?}, and the tool image is one \
                 position-independent executable"
            ));
        }
        let (mut loads, mut end) = (Vec::new(), 0u64);
        for line in headers(listing)? {
            let words: Vec<_> = line.split_ascii_whitespace().collect();
            if words.first() != Some(&"LOAD") {
                continue;
            }
            let hex = |at: usize| {
                let digits = words.get(at).and_then(|word| word.strip_prefix("0x"));
                let digits = digits.filter(|digits| digits.bytes().all(|b| b.is_ascii_hexdigit()));
                let read = digits.and_then(|digits| u64::from_str_radix(digits, 16).ok());
                read.ok_or_else(|| format!("{line:?} holds no hexadecimal number as word {at}"))
            };
            let (start, file, length) = (hex(2)?, hex(4)?, hex(5)?);
            if start < end {
                return Err(format!(
                    "{line:?} starts below the end of the segment before it"
                ));
            }
            if file > length {
                return Err(format!("{line:?} holds more file bytes than memory"));
            }
            if loads.is_empty() && file == 0 {
                return Err(format!("{line:?}, the first segment, holds no file bytes"));
            }
            let past = || format!("{line:?} ends past the range of u64");
            end = start.checked_add(length).ok_or_else(past)?;
            loads.push((start, length));
        }
        if loads.is_empty() {
            return Err("the listing holds no LOAD segment".to_owned());
        }
        if page == 0 || !page.is_multiple_of(1024) {
            return Err(format!(
                "a page of {page} bytes is no whole number of kibibytes above zero"
            ));
        }
        let controls = release.chars().any(char::is_control);
        if controls || empty_page(release).is_none() {
            return Err(format!("{release:?} names no kernel release"));
        }
        let sized = |bytes: Option<u64>, what: &str| {
            let fault = || format!("the image's {what} at pages of {page} bytes leaves u64");
            bytes.map(|bytes| bytes / 1024).ok_or_else(fault)
        };
        Ok(Self {
            sizes: Sizes {
                kept_kib: sized(kept(&loads, page, release), "kept pages")?,
                span_kib: sized(span(&loads, page), "span")?,
            },
            page_kib: page / 1024,
        })
    }
}

/// `headers` returns the program-header lines of a `readelf -lW` listing: the lines between the
/// column heading under `Program Headers:` and the next blank line, excluding bracketed notes
/// such as the interpreter's.
///
/// # Errors
///
/// `headers` returns an error if the listing holds the line
/// `There are N program headers, starting at offset M` or the line `Program Headers:` other than
/// once, if `N` is not a decimal count, if the first word of the table's first line is not
/// `Type`, if the number of returned rows differs from `N`, or if the table runs to the end of
/// the listing and its last line has no line feed.
fn headers(listing: &str) -> Result<Vec<&str>, String> {
    const TABLE: &str = "Program Headers:";
    fn count(line: &str) -> Option<&str> {
        let rest = line.strip_prefix("There are ")?;
        Some(rest.split_once(" program headers, starting at offset ")?.0)
    }
    let counts: Vec<&str> = listing.lines().filter_map(count).collect();
    let [count] = counts.as_slice() else {
        return Err(format!(
            "the listing announces its program headers {} times",
            counts.len()
        ));
    };
    let digits = !count.is_empty() && count.bytes().all(|byte| byte.is_ascii_digit());
    let announced = digits.then(|| count.parse::<usize>().ok()).flatten();
    let announced = announced.ok_or_else(|| {
        format!("the listing announces {count:?} program headers, which is no count")
    })?;
    let tables = listing.lines().filter(|line| *line == TABLE).count();
    if tables != 1 {
        return Err(format!(
            "the listing holds the line {TABLE:?} {tables} times"
        ));
    }
    let mut table = listing.lines().skip_while(|line| *line != TABLE).skip(1);
    let heading = table
        .next()
        .and_then(|line| line.split_ascii_whitespace().next());
    if heading != Some("Type") {
        return Err("the listing's program headers have no column heading".to_owned());
    }
    let (mut rows, mut closed) = (Vec::new(), false);
    for line in table {
        if line.trim().is_empty() {
            closed = true;
            break;
        }
        if !line.trim_start().starts_with('[') {
            rows.push(line);
        }
    }
    if rows.len() != announced {
        return Err(format!(
            "the listing announces {announced} program headers and holds {} of their lines",
            rows.len()
        ));
    }
    if !closed && !listing.ends_with('\n') {
        return Err("the listing ends inside its program headers".to_owned());
    }
    Ok(rows)
}

/// `empty_page` returns whether Linux of `release` maps the page that holds the start of a
/// `LOAD` segment of length zero. Linux maps zero pages for that segment from 6.7 on, from
/// 6.6.92 on in the 6.6 series and from 6.1.140 on in the 6.1 series, and maps that page in
/// every other release. `empty_page` requires a decimal `major.minor` prefix, and a decimal
/// patch number where a second dot follows, each in the `u32` range; otherwise it returns
/// `None`.
fn empty_page(release: &str) -> Option<bool> {
    let number = |text: &str| -> Option<(u32, usize)> {
        let digits = text.len() - text.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        Some((text[..digits].parse().ok()?, digits))
    };
    let (major, at) = number(release)?;
    let rest = release[at..].strip_prefix('.')?;
    let (minor, at) = number(rest)?;
    let patch = match rest[at..].strip_prefix('.') {
        Some(rest) => number(rest)?.0,
        None => 0,
    };
    let none = match (major, minor) {
        (6, 6) => patch >= 92,
        (6, 1) => patch >= 140,
        _ => (major, minor) >= (6, 7),
    };
    Some(!none)
}

/// `kept` gives the bytes of the pages of `page` bytes that the segments of `loads` cover, each
/// segment a start and a length in ascending order of the starts. A page that two segments
/// share counts once. A zero-length segment at an unaligned start covers its start page when
/// `empty_page(release)` returns `Some(true)`; an aligned zero-length segment or one for which
/// `empty_page(release)` returns `Some(false)` covers zero pages. `kept` gives `None` when
/// `empty_page(release)` returns `None`, for a `page` of zero, and where a sum exceeds
/// `u64::MAX`.
fn kept(loads: &[(u64, u64)], page: u64, release: &str) -> Option<u64> {
    let empty_page = empty_page(release)?;
    if page == 0 {
        return None;
    }
    let (mut covered, mut bytes) = (0u64, 0u64);
    for &(start, length) in loads {
        if length == 0 && !empty_page {
            continue;
        }
        let first = start.checked_div(page)?.checked_mul(page)?;
        let end = start
            .checked_add(length)?
            .div_ceil(page)
            .checked_mul(page)?;
        let first = first.max(covered);
        if end > first {
            bytes = bytes.checked_add(end - first)?;
            covered = end;
        }
    }
    Some(bytes)
}

fn span(loads: &[(u64, u64)], page: u64) -> Option<u64> {
    let (mut lowest, mut furthest) = (u64::MAX, 0u64);
    for &(start, length) in loads {
        lowest = lowest.min(start);
        furthest = furthest.max(start.checked_add(length)?);
    }
    if loads.is_empty() {
        return None;
    }
    let first = lowest.checked_div(page)?.checked_mul(page)?;
    let end = furthest.div_ceil(page).checked_mul(page)?;
    end.checked_sub(first)
}

/// The replay rejects a `readelf` output stream larger than `LISTED` bytes.
const LISTED: u64 = 1 << 20;

/// `readelf` returns what `readelf <flag>` writes on standard output for the built tool image.
///
/// # Panics
///
/// `readelf` passes [`LIMIT`] to [`listed`] and panics with its error message if [`listed`]
/// returns `Err`.
pub(super) fn readelf(flag: &str) -> String {
    listed(OsStr::new("readelf"), flag, LIMIT).unwrap_or_else(|fault| panic!("{fault}"))
}

/// `listed` runs `program <flag> <tool image>` under `LC_ALL=C` with the null device as standard
/// input. Each output stream goes to a file in a new scratch directory, which `listed` removes.
/// It returns the standard output of a run that exits 0.
///
/// # Errors
///
/// Each error starts with the command. `listed` returns one if the program fails to start, exits
/// with another status, or writes standard output that is not UTF-8. If the program is still
/// running when polled and either `limit` has elapsed or a stream exceeds [`LISTED`] bytes,
/// `listed` returns an error that ends with the result of [`halted`]. If `try_wait()` fails,
/// `listed` includes the wait error in its diagnostic.
fn listed(program: &OsStr, flag: &str, limit: Duration) -> Result<String, String> {
    let binary = env!("CARGO_BIN_EXE_kestrike-tools");
    let parent = fs::canonicalize(scratch_root()).expect("the scratch root resolves");
    let kept = fresh(&parent, "chaos-recorded-");
    let ((stdout, out), (stderr, err)) = (
        Capture::made(&kept, "stdout"),
        Capture::made(&kept, "stderr"),
    );
    let run = || {
        let mut child = Command::new(program)
            .args([flag, binary])
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(stdout)
            .stderr(stderr)
            .spawn()
            .map_err(|error| format!("the program does not start: {error}"))?;
        let begun = Instant::now();
        let status = loop {
            let flooded = out.longer(LISTED) || err.longer(LISTED);
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if !flooded && begun.elapsed() < limit => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Ok(None) => {
                    let fault = if flooded {
                        format!("a stream holds more than {LISTED} bytes")
                    } else {
                        format!("the program has not ended within {limit:?}")
                    };
                    return Err(format!("{fault}: {}", halted(&mut child)));
                }
                Err(error) => return Err(format!("the wait for the program fails: {error}")),
            }
        };
        let (out, err) = (out.read(LISTED)?, err.read(LISTED)?);
        if !status.success() {
            let said = String::from_utf8_lossy(&err);
            return Err(format!("the program ended by {status}: {said}"));
        }
        String::from_utf8(out).map_err(|_| "standard output is no UTF-8 text".to_owned())
    };
    let ran = run();
    drop((out, err));
    fs::remove_dir_all(&kept).expect("the listing's directory is removed");
    ran.map_err(|fault| format!("{} {flag} {binary}: {fault}", program.display()))
}

/// `halted` calls `kill()` on `child` and polls `try_wait()` for up to ten seconds. It returns
/// the kill result and the last poll result as text.
fn halted(child: &mut std::process::Child) -> String {
    let killed = child.kill();
    let begun = Instant::now();
    loop {
        match child.try_wait() {
            Ok(None) if begun.elapsed() < Duration::from_secs(10) => {
                std::thread::sleep(Duration::from_millis(5));
            }
            ended => return format!("{killed:?}, {ended:?}"),
        }
    }
}

/// `image` reads the segments of the built tool image once for the test process.
///
/// # Panics
///
/// Initialization panics if `readelf` fails to run, exits unsuccessfully, or emits invalid UTF-8;
/// if `sysconf` returns a negative page size; if `fs::read_to_string` fails; or if `Image::read`
/// returns an error.
pub(super) fn image() -> &'static Image {
    static IMAGE: OnceLock<Image> = OnceLock::new();
    IMAGE.get_or_init(|| {
        let listing = readelf("-lW");
        // SAFETY: `sysconf` takes one integer and reads no memory of the caller.
        let page =
            u64::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).expect("a page size");
        let release = fs::read_to_string("/proc/sys/kernel/osrelease").expect("a kernel release");
        Image::read(&listing, page, release.trim_end()).unwrap_or_else(|fault| panic!("{fault}"))
    })
}

/// The same-limit replay starts the tool under the input row's limit as [`Room::limit`] moves
/// it for the built image. The headroom case starts it with the named kibibytes less.
#[derive(Clone, Copy)]
pub(super) enum AddressSpace {
    Recorded,
    Less(u64),
    /// An unlimited start uses the child's hard address space limit, even when that limit is
    /// finite.
    Unlimited,
}

/// The largest excess, in kibibytes, of the span's growth over the kept pages' growth that
/// [`moved`] accepts.
const SURPLUS_KIB: u64 = 1024;

/// The conditions under which [`moved`] returns `Err`.
#[derive(Debug, PartialEq, Eq)]
enum Unmoved {
    /// The limit is below zero, or its bytes exceed `u64::MAX`.
    Range,
    /// The span grew this many kibibytes more than the kept pages, an excess above
    /// [`SURPLUS_KIB`].
    Surplus(u128),
}

impl std::fmt::Display for Unmoved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Range => f.write_str("the result is below zero or its bytes leave u64"),
            Self::Surplus(surplus) => write!(
                f,
                "the image's span grew {surplus} KiB more than its kept pages, so a start under \
                 the moved limit would have that much more room above its kept pages than its \
                 row had. The bound on that room is {SURPLUS_KIB} KiB, before the limit is \
                 rounded up to the host's page"
            ),
        }
    }
}

fn moved(recorded: u64, image: &Image, base: Sizes, less: u64) -> Result<u64, Unmoved> {
    let grown = |now: u64, then: u64| i128::from(now) - i128::from(then);
    let kept = grown(image.sizes.kept_kib, base.kept_kib);
    let span = grown(image.sizes.span_kib, base.span_kib);
    let surplus = span - kept;
    if surplus > i128::from(SURPLUS_KIB) {
        return Err(Unmoved::Surplus(surplus.unsigned_abs()));
    }
    let page = i128::from(image.page_kib);
    let paged = |kib: i128| Some((kib + page - 1).checked_div_euclid(page)? * page);
    let full = paged(i128::from(recorded) + kept.max(span));
    let limit = full.zip(paged(i128::from(less)));
    let limit = limit.and_then(|(full, less)| u64::try_from(full - less).ok());
    limit
        .filter(|limit| limit.checked_mul(1024).is_some())
        .ok_or(Unmoved::Range)
}

/// The sizes of one architecture's entry in the file's `tool_room`, in kibibytes.
#[derive(Clone, Copy, Debug)]
pub(super) struct Room {
    /// The two extents of the image the rows' limits are counted from.
    pub(super) base: Sizes,
    /// The room the starts nearest the image's size keep to spare.
    pub(super) headroom: u64,
}

const ARCHITECTURES: [&str; 2] = ["aarch64", "x86_64"];

impl Room {
    /// `read` validates every entry in `tool_room` before returning the sizes for `architecture`.
    ///
    /// # Errors
    ///
    /// `read` requires `tool_room` to be an object with exactly the members of
    /// [`ARCHITECTURES`] in order, and each of them to be
    /// an object with exactly these members in order: `base_kept_kib`,
    /// `base_span_kib`, `headroom_kib`. Each is a whole number above zero, and `base_span_kib` is
    /// at least `base_kept_kib`. `read` names the first requirement the file fails.
    fn read(document: &Document, architecture: &str) -> Result<Self, String> {
        let held = document.member("tool_room").and_then(object);
        let held = held.ok_or("the file holds its tool_room as an object")?;
        let keys: Vec<&str> = held.iter().filter_map(|(key, _)| key.to_str()).collect();
        if held.iter().count() != ARCHITECTURES.len() || keys != ARCHITECTURES {
            return Err(format!("the members of tool_room are {keys:?} and others"));
        }
        let mut found = None;
        for name in ARCHITECTURES {
            let sizes = held.get(name).and_then(object);
            let sizes = sizes.ok_or_else(|| format!("tool_room holds {name} as no object"))?;
            let room = Self::sized(name, sizes)?;
            if name == architecture {
                found = Some(room);
            }
        }
        found.ok_or_else(|| format!("tool_room holds no sizes for {architecture}"))
    }

    fn sized(name: &str, held: &Object) -> Result<Self, String> {
        let keys: Vec<&str> = held.iter().filter_map(|(key, _)| key.to_str()).collect();
        const MEMBERS: [&str; 3] = ["base_kept_kib", "base_span_kib", "headroom_kib"];
        if held.iter().count() != MEMBERS.len() || keys != MEMBERS {
            return Err(format!(
                "the members of tool_room's {name} are {keys:?} and others"
            ));
        }
        let size = |key: &str| {
            let read = match held.get(key) {
                Some(Value::Integer(size)) => size.to_string().parse::<u64>().ok(),
                _ => None,
            };
            let read = read.filter(|size| *size > 0);
            read.ok_or_else(|| {
                format!("tool_room holds {name}'s {key} as no whole number above zero")
            })
        };
        let base = Sizes {
            kept_kib: size("base_kept_kib")?,
            span_kib: size("base_span_kib")?,
        };
        let headroom = size("headroom_kib")?;
        if base.span_kib < base.kept_kib {
            return Err(format!(
                "tool_room holds {name}'s base_span_kib below its base_kept_kib"
            ));
        }
        Ok(Self { base, headroom })
    }

    /// `of` reads the file's `tool_room` and panics with the fault [`Room::read`] names.
    pub(super) fn of(document: &Document) -> Self {
        Self::read(document, std::env::consts::ARCH).unwrap_or_else(|fault| panic!("{fault}"))
    }

    /// `limit` gives the kibibytes a start of `row` runs under: the row's limit as [`moved`]
    /// moves it from the base to the built image, less what `address_space` takes off. An
    /// unlimited start has none.
    ///
    /// # Panics
    ///
    /// `limit` panics for a row that names no limit and where [`moved`] gives none.
    pub(super) fn limit(self, row: &Object, address_space: AddressSpace) -> Option<u64> {
        let less = match address_space {
            AddressSpace::Recorded => 0,
            AddressSpace::Less(less) => less,
            AddressSpace::Unlimited => return None,
        };
        let limit = self.limited(row, less, image());
        Some(limit.unwrap_or_else(|fault| panic!("{fault}")))
    }

    fn limited(self, row: &Object, less: u64, image: &Image) -> Result<u64, String> {
        let recorded = whole(row, "address_space").expect("a row names its address space limit");
        moved(recorded, image, self.base, less).map_err(|fault| {
            format!(
                "{}: {recorded} KiB moved from the base {:?} to the image {:?} at pages of {} \
                 KiB, less {less} KiB, is no limit: {fault}",
                text_of(row, "id"),
                self.base,
                image.sizes,
                image.page_kib
            )
        })
    }
}

/// `Both` and `Soft` take address space limits in kibibytes.
#[derive(Clone, Copy)]
enum Step {
    /// The shell runs `ulimit -v`, which sets the soft and the hard limit.
    Both(u64),
    /// The shell runs `ulimit -S -v`, which sets the soft limit.
    Soft(u64),
    /// An unlimited start uses the child's hard address space limit, even when that limit is
    /// finite.
    Raised,
}

fn limits_ahead(command: &mut Command, step: Step, ceiling: Option<u64>) {
    use std::os::unix::process::CommandExt as _;

    let raised = matches!(step, Step::Raised);
    if let Some(hard_bytes) = ceiling {
        let soft_ahead_of_the_raise = hard_bytes / 2;
        let soft_bytes = if raised {
            soft_ahead_of_the_raise
        } else {
            hard_bytes
        };
        under(command, soft_bytes, hard_bytes);
    }
    if !raised {
        return;
    }
    // SAFETY: the closure runs in the child between fork and exec, where it must take no lock
    // and allocate nothing. Its calls are `getrlimit64` and `setrlimit64` on an `rlimit64` of its
    // own frame. The closure reads `errno` immediately after a failed limit call.
    unsafe {
        command.pre_exec(|| {
            let mut limit = libc::rlimit64 {
                rlim_cur: 0,
                rlim_max: 0,
            };
            if libc::getrlimit64(libc::RLIMIT_AS, &mut limit) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            limit.rlim_cur = limit.rlim_max;
            if libc::setrlimit64(libc::RLIMIT_AS, &limit) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

/// The shell executes `program` behind its limit step. The replays pass the built tool, and
/// [`probed`] passes a stand-in that reads its own limits.
fn started_below(
    tree: &Tree,
    row: &Object,
    step: Step,
    ceiling: Option<u64>,
    program: &OsStr,
) -> (Outcome, bool) {
    assert_eq!(row.get("cwd").and_then(string), Some("<scratch>"));
    let search = std::env::var_os("PATH").expect("the test process has a search path");
    let kept = tree.root.parent().expect("a tree stands in its scratch");
    let ((stdout, out), (stderr, err)) = (stream(row, kept, "stdout"), stream(row, kept, "stderr"));
    let shell_step = match step {
        Step::Both(limit) => Some((format!("ulimit -v {limit}"), limit)),
        Step::Soft(limit) => Some((format!("ulimit -S -v {limit}"), limit)),
        Step::Raised => None,
    };
    let mut script = match &shell_step {
        Some((set, _)) => format!("{set} 2>/dev/null || exit {REFUSED}; exec \"$@\""),
        None => "exec \"$@\"".to_owned(),
    };
    for (number, name) in [(1, "stdout"), (2, "stderr")] {
        if end(row, name) == "closed" {
            script.push_str(&format!(" {number}>&-"));
        }
    }
    let words = items_of(row, "args").iter();
    let mut command = Command::new(executable_on("sh", &search));
    command
        .args(["-c", &script, "sh"])
        .arg(program)
        .arg(&tree.root)
        .arg(tool_of(row))
        .args(words.map(|word| tree.fill(string(word).expect("an argument is text"))))
        .current_dir(&tree.root)
        .env_clear()
        .envs(environment(row))
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(stderr);
    limits_ahead(&mut command, step, ceiling);
    let mut child = command.spawn().expect("the tool starts");
    let begun = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().expect("the start is waited for") {
            break status;
        }
        if begun.elapsed() > LIMIT {
            let killed = child.kill();
            let ended = child.wait();
            panic!(
                "{}: the tool ran past {LIMIT:?}: {killed:?}, {ended:?}",
                text_of(row, "id")
            );
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    if let Some((_, limit)) = shell_step {
        assert_ne!(
            status.code(),
            Some(REFUSED),
            "{}: the shell could not set an address space limit of {limit} KiB, or the tool \
             gave the shell's status for that, {REFUSED}",
            text_of(row, "id")
        );
    }
    let code = status
        .code()
        .or_else(|| status.signal().map(|signal| 128 + signal))
        .and_then(|code| u8::try_from(code).ok());
    let outcome = Outcome {
        stdout: read(out.as_ref()),
        stderr: read(err.as_ref()),
        exit: code.unwrap_or_else(|| panic!("{}: the tool ended by {status}", text_of(row, "id"))),
    };
    (outcome, out.is_some() && err.is_some())
}

/// `listed_locales` gives the names `locale -a` prints, and none where the program does not
/// start or fails.
pub(super) fn listed_locales() -> Vec<String> {
    let listed = Command::new("locale").arg("-a").output();
    let Ok(listed) = listed else {
        return Vec::new();
    };
    if !listed.status.success() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&listed.stdout);
    text.lines().map(str::to_owned).collect()
}

pub(super) fn eligible(row: &Object, locales: &[String]) -> bool {
    let start = row.get("start").and_then(object).expect("a row's start");
    let named = start.get("locale").and_then(string);
    let archive = match whole(row, "locale_archive") {
        None => true,
        Some(size) => fs::metadata(ARCHIVE).is_ok_and(|held| held.len() == size),
    };
    archive && named.is_none_or(|name| locales.iter().any(|listed| listed == name))
}

fn conditional(row: &Object) -> bool {
    let start = row.get("start").and_then(object).expect("a row's start");
    start.get("locale_archive").is_some() || start.get("locale").is_some()
}

/// `unframed` gives `recorded` without the frame lines of each traceback in it: a line that
/// starts `  File "`, and the line behind it where that line starts with four spaces, the
/// frame's source line.
fn unframed(recorded: &str) -> String {
    let mut kept = String::new();
    let mut framed = false;
    for line in recorded.split_inclusive('\n') {
        let source = framed && line.starts_with("    ");
        framed = line.starts_with("  File \"");
        if !framed && !source {
            kept.push_str(line);
        }
    }
    kept
}

pub(super) fn differences(document: &Document, row: &Object, since: &str) -> Vec<String> {
    compare(document, row, row, since, AddressSpace::Recorded)
}

/// `compare` starts `row` on its own tree with its own stream dispositions, under `address_space`.
/// `recording` supplies the expected status, streams and changed files. The same-limit replay
/// passes `row` for both and selects `AddressSpace::Recorded`.
pub(super) fn compare(
    document: &Document,
    row: &Object,
    recording: &Object,
    since: &str,
    address_space: AddressSpace,
) -> Vec<String> {
    Observation::run(document, row, address_space).against(recording, since)
}

/// One start and its tree, kept so comparisons with different recordings use the same result.
pub(super) struct Observation {
    tree: Tree,
    before: Snapshot,
    result: Outcome,
    space: AddressSpace,
    limit: Option<u64>,
    captured: bool,
}

fn stopped(result: &Outcome, exit: u8, stderr: &[u8], before: &Snapshot, after: &Snapshot) -> bool {
    result.exit == exit && result.stdout.is_empty() && result.stderr == stderr && before == after
}

impl Observation {
    pub(super) fn run(document: &Document, row: &Object, space: AddressSpace) -> Self {
        Self::below(document, row, space, None)
    }

    /// `below` is [`Observation::run`] with `ceiling` as [`started_below`] reads it.
    fn below(document: &Document, row: &Object, space: AddressSpace, ceiling: Option<u64>) -> Self {
        let limit = Room::of(document).limit(row, space);
        let tree = Tree::build(document, row);
        tree.sources("chaos_judges");
        planted(&tree, row);
        let before = snapshot(&tree.root);
        let step = limit.map_or(Step::Raised, Step::Both);
        let tool = OsStr::new(env!("CARGO_BIN_EXE_kestrike-tools"));
        let (result, captured) = started_below(&tree, row, step, ceiling, tool);
        Self {
            tree,
            before,
            result,
            space,
            limit,
            captured,
        }
    }

    pub(super) fn space(&self) -> AddressSpace {
        self.space
    }

    pub(super) fn limit(&self) -> Option<u64> {
        self.limit
    }

    pub(super) fn exit(&self) -> u8 {
        self.result.exit
    }

    pub(super) fn silent(&self) -> bool {
        self.captured && self.stopped_before_judging(self.result.exit, b"")
    }

    pub(super) fn stopped_before_judging(&self, exit: u8, stderr: &[u8]) -> bool {
        let after = snapshot(&self.tree.root);
        stopped(&self.result, exit, stderr, &self.before, &after)
    }

    pub(super) fn against(&self, recording: &Object, since: &str) -> Vec<String> {
        let adapt = |row: &Object, part: Part<'_>, recorded: String, gave: &[u8]| match part {
            Part::File(_) => receipt(row, tool_of(row), &recorded, gave, since),
            Part::Stderr => Ok(unframed(&recorded)),
            Part::Stdout => Ok(recorded),
        };
        self.result
            .differs(&self.tree, &self.before, recording, &adapt)
    }
}

/// The strict diagnostic keeps both results in its output while the scratch receipt still exists.
/// It lists each changed regular file by SHA-256 or `unreadable` and prints changed receipts
/// of up to 64 KiB in full.
pub(super) fn literal_result(document: &Document, row: &Object, since: &str) -> Vec<String> {
    use super::support::Entry;
    use std::io::Read as _;
    use std::os::unix::fs::OpenOptionsExt as _;
    let seen = Observation::run(document, row, AddressSpace::Recorded);
    let differences = seen.against(row, since);
    if differences.is_empty() {
        return differences;
    }
    let id = text_of(row, "id");
    let value = |key| json::line(row.get(key).expect("a recorded result member"));
    println!(
        "{id} recorded: exit={} stdout={} stderr={} written={}",
        value("exit"),
        value("stdout"),
        value("stderr"),
        value("written")
    );
    let bytes =
        |s: &[u8]| std::str::from_utf8(s).map_or_else(|_| format!("{s:?}"), |s| format!("{s:?}"));
    println!(
        "{id} observed: exit={} stdout={} stderr={}",
        seen.result.exit,
        bytes(&seen.result.stdout),
        bytes(&seen.result.stderr)
    );
    let after = snapshot(&seen.tree.root);
    for (name, entry) in &after {
        if seen.before.get(name) == Some(entry) {
            continue;
        }
        println!("{id} observed entry {name}: {entry:?}");
        if name.starts_with("chaos/receipts/") && matches!(entry, Entry::File(_)) {
            let file = File::options()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(seen.tree.below(name))
                .expect("the changed receipt opens");
            let mut data = Vec::new();
            file.take(65537)
                .read_to_end(&mut data)
                .expect("the changed receipt reads");
            if data.len() <= 65536 {
                println!("{id} observed receipt {name}: {}", bytes(&data));
            }
        }
    }
    for name in seen.before.keys().filter(|name| !after.contains_key(*name)) {
        println!("{id} observed removal: {name}");
    }
    differences
}

/// `replay` takes the rows for which [`conditional`] gives `conditional_rows`, starts each
/// that is [`eligible`] and gives the ids of the rows it started and of the rows it left.
///
/// # Panics
///
/// `replay` panics with each started row whose result differs from its recording.
fn replay(conditional_rows: bool) -> (Vec<String>, Vec<String>) {
    let (document, _) = document(NAME);
    let since = now();
    let locales = listed_locales();
    let rows = document
        .rows()
        .filter(|row| conditional(row) == conditional_rows);
    let (mut ran, mut left) = (Vec::new(), Vec::new());
    let mut faults = Vec::new();
    for row in rows {
        let id = text_of(row, "id").to_owned();
        if !eligible(row, &locales) {
            left.push(id);
            continue;
        }
        let found = literal_result(&document, row, &since);
        if !found.is_empty() {
            faults.push(format!("{id}: {}", found.join("; ")));
        }
        ran.push(id);
    }
    assert!(
        faults.is_empty(),
        "{} rows differ\n{}",
        faults.len(),
        faults.join("\n")
    );
    (ran, left)
}

#[test]
#[ignore = "strict address-space replay compares every eligible start with its own recording"]
fn each_judge_tool_gives_each_recorded_row_under_its_address_space_limit() {
    let (ran, left) = replay(false);
    assert_eq!((ran.len(), left.len()), (UNCONDITIONAL, 0));
}

#[test]
#[ignore = "strict address-space replay compares every eligible start with its own recording"]
fn each_judge_tool_gives_each_row_recorded_under_the_recorder_s_locales() {
    let (ran, left) = replay(true);
    assert_eq!(ran.len() + left.len(), CONDITIONAL);
    for id in &ran {
        println!("ran: {id}");
    }
    for id in &left {
        println!("left, its locale archive or its locale is not the recorder's: {id}");
    }
    println!("{} of {CONDITIONAL} conditional rows ran", ran.len());
}

#[test]
fn the_tool_s_listing_of_its_sources_is_refused_as_the_script_s_listing_is() {
    let (document, _) = document(NAME);
    let since = now();
    let rows = hasher_rows();
    let [row] = rows.as_slice() else {
        panic!("one row plants sources: {}", rows.len());
    };
    assert_eq!(whole(row, "address_space"), Some(36000));
    assert!(text_of(row, "stderr").ends_with("\nMemoryError\n"));
    assert_eq!(differences(&document, row, &since), [""; 0]);
}

#[test]
fn one_command_is_refused_under_one_limit_and_held_under_another() {
    let (document, rows) = document(NAME);
    assert_eq!(document.rows().count(), rows);
    let same = |left: &Object, right: &Object| {
        ["tool", "args", "env"]
            .iter()
            .all(|key| left.get(key) == right.get(key))
    };
    let exit = |row: &Object| match row.get("exit") {
        Some(Value::Integer(code)) => code.to_string(),
        other => panic!("a row's exit is an integer: {other:?}"),
    };
    let refused = document.rows().filter(|row| {
        exit(row) == "2" && text_of(row, "stdout").contains(": invalid: judge fault: MemoryError: ")
    });
    let pairs = refused
        .filter(|refused| {
            document
                .rows()
                .any(|held| same(held, refused) && exit(held) == "0")
        })
        .count();
    assert_eq!(pairs, 19);
}

/// A shell that exits 1 when it cannot set the limit matches the stderr-closed row's recorded
/// result.
#[test]
fn a_start_whose_shell_cannot_set_the_limit_fails_and_gives_no_result() {
    const START: &str = "cluster-stale-read.ks-cluster-link-faults.0001-sound.lc_all-c.\
                         address-space-25000.stderr-";
    let (document, _) = document(NAME);
    let found = |end: &str| {
        let id = format!("{START}{end}");
        let row = document.rows().find(|row| text_of(row, "id") == id);
        row.unwrap_or_else(|| panic!("the file holds {id}"))
    };
    let row = found("closed");
    assert!(matches!(row.get("exit"), Some(Value::Integer(code)) if code.to_string() == "1"));
    assert_eq!((text_of(row, "stdout"), text_of(row, "stderr")), ("", ""));
    assert!(items_of(row, "written").is_empty());
    let ceiling = finite_ceiling();
    let limit = ceiling / 1024 + 1;
    let within = ceiling - ceiling % 1024;
    let taken = |step| probed(row, step, ceiling);
    assert_eq!(taken(Step::Soft(limit - 1)), [Some(within), Some(ceiling)]);
    assert_eq!(taken(Step::Both(limit - 1)), [Some(within); 2]);
    let owed = |state: &str| {
        format!("{START}{state}: the shell could not set an address space limit of {limit} KiB")
    };
    let both = || taken(Step::Both(limit));
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(both)) {
        // If the child has permission to raise its hard limit, `Step::Both(limit)` sets both
        // limits to `limit` KiB.
        Ok(raised) => assert_eq!(raised, [limit.checked_mul(1024); 2]),
        Err(said) => {
            let said = said.downcast::<String>().expect("a panic with a message");
            assert!(said.contains(&owed("closed")), "{said}");
        }
    }
    let tool = OsStr::new(env!("CARGO_BIN_EXE_kestrike-tools"));
    for state in ["closed", "broken", "full"] {
        let row = found(state);
        assert_eq!(end(row, "stderr"), state);
        let tree = Tree::build(&document, row);
        tree.sources("chaos_judges");
        let before = snapshot(&tree.root);
        let start = || started_below(&tree, row, Step::Soft(limit), Some(ceiling), tool);
        let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(start));
        let said = match refused {
            Ok((result, _)) => panic!("{state}: a refused limit gave exit {}", result.exit),
            Err(said) => *said.downcast::<String>().expect("a panic with a message"),
        };
        assert!(said.contains(&owed(state)), "{said}");
        assert_eq!(
            snapshot(&tree.root),
            before,
            "{state}: a started tool writes"
        );
    }
}

/// The hard address space limit, in bytes, that a case sets in a forked child: 2^40 + 1, one byte
/// above a multiple of the shell's kibibyte, capped by [`Limit::ceiling`] at the test process's
/// own hard limit.
fn finite_ceiling() -> u64 {
    const CEILING: u64 = (1 << 40) + 1;
    Limit::AddressSpace.ceiling(CEILING)
}

/// `probed` starts a stand-in through [`started_below`], with `row`'s streams and with `ceiling`
/// as the hard limit before `step`. `probed` returns the soft and hard address space limits, in
/// that order, that the stand-in reads from its own `/proc/self/limits`.
///
/// # Panics
///
/// `probed` panics if [`started_below`] panics, if the stand-in exits with a nonzero status, or
/// if [`Limit::shown`] returns an error.
fn probed(row: &Object, step: Step, ceiling: u64) -> [Option<u64>; 2] {
    let tree = Tree::empty();
    let kept = tree.root.parent().expect("a tree stands in its scratch");
    let probe = kept.join("probe");
    executable(&probe, "#!/bin/sh\nexec cat /proc/self/limits\n");
    let (reader, _) = started_below(&tree, row, step, Some(ceiling), probe.as_os_str());
    let said = String::from_utf8_lossy(&reader.stderr);
    assert_eq!(reader.exit, 0, "{said}");
    let shown = Limit::AddressSpace.shown(&reader.stdout);
    shown.unwrap_or_else(|fault| panic!("{fault}"))
}

#[test]
fn an_unlimited_start_below_a_finite_hard_limit_gives_the_recorded_completion() {
    let (document, _) = document(NAME);
    let since = now();
    let locales = listed_locales();
    let completed = |row: &Object| {
        matches!(row.get("exit"), Some(Value::Integer(code)) if code.to_string() == "0")
            && !items_of(row, "written").is_empty()
    };
    let row = document
        .rows()
        .find(|row| eligible(row, &locales) && completed(row))
        .expect("the file holds a completed row with a receipt");
    let ceiling = Some(finite_ceiling());
    let seen = Observation::below(&document, row, AddressSpace::Unlimited, ceiling);
    assert_eq!(seen.against(row, &since), [""; 0]);
}

#[test]
fn an_unlimited_start_sets_its_soft_limit_to_a_finite_hard_limit() {
    let (document, _) = document(NAME);
    let captured = |row: &&Object| end(row, "stdout").is_empty() && end(row, "stderr").is_empty();
    let row = document.rows().find(captured);
    let row = row.expect("the file holds a row whose output streams are files");
    let ceiling = finite_ceiling();
    assert_eq!(probed(row, Step::Raised, ceiling), [Some(ceiling); 2]);
}

#[test]
fn an_altered_line_and_an_altered_exit_make_the_limit_replay_fail() {
    let (document, _) = document(NAME);
    let since = now();
    let locales = listed_locales();
    let row = document
        .rows()
        .find(|row| eligible(row, &locales) && !items_of(row, "written").is_empty())
        .expect("the file holds a row with a receipt");
    assert_eq!(differences(&document, row, &since), [""; 0]);
    let line = text_of(row, "stdout").replace(": invalid: ", ": held: ");
    assert_ne!(line, text_of(row, "stdout"));
    let found = differences(&document, &with_text(row, "stdout", &line), &since);
    assert!(
        found.iter().any(|one| one.starts_with("stdout: ")),
        "{found:?}"
    );
    let found = differences(&document, &with_exit(row, 0), &since);
    assert!(
        found.iter().any(|one| one.starts_with("exit: ")),
        "{found:?}"
    );
    let mut bare = row.clone();
    bare.insert("written", Value::Array(Vec::new()));
    let found = differences(&document, &bare, &since);
    assert!(
        found.iter().any(|one| one.contains("the row records none")),
        "{found:?}"
    );
}

#[test]
fn each_row_holds_the_script_s_result_and_no_other() {
    let (document, _) = document(NAME);
    let other: Vec<&str> = document
        .rows()
        .filter(|row| row.get("kept").is_some())
        .map(|row| text_of(row, "id"))
        .collect();
    assert_eq!(other, [""; 0]);
}

#[test]
fn a_recorded_traceback_loses_its_frame_lines_and_keeps_every_other_line() {
    let recorded = "Error processing line 1 of a.pth:\n\nFatal Python error: init\n\
                    Traceback (most recent call last):\n  File \"a.py\", line 1, in <module>\n    \
                    main()\n  File \"<frozen x>\", line 2, in f\nOSError: [Errno 12] no\n\n\
                    During handling of the above exception, another exception occurred:\n\n\
                    Traceback (most recent call last):\n  File \"b.py\", line 3, in g\n    \
                    data = file.read(bound + 1)\nMemoryError\n";
    let kept = "Error processing line 1 of a.pth:\n\nFatal Python error: init\n\
                Traceback (most recent call last):\nOSError: [Errno 12] no\n\n\
                During handling of the above exception, another exception occurred:\n\n\
                Traceback (most recent call last):\nMemoryError\n";
    assert_eq!(unframed(recorded), kept);
    let line = "ks-row: cannot report the verdict: MemoryError\n";
    assert_eq!(unframed(line), line);
}

/// Two layouts that keep the same pages give the same size whatever lies between their
/// segments, and a segment that grows inside its last page keeps the size where one byte past
/// the page adds a page.
#[test]
fn the_mapped_size_counts_each_kept_page_once_and_no_page_between_segments() {
    let kept = |loads: &[(u64, u64)], page| kept(loads, page, "6.12.0");
    assert_eq!(kept(&[(0, 0x1800), (0x10000, 0x800)], 0x1000), Some(0x3000));
    assert_eq!(kept(&[(0, 0x1800), (0x40000, 0x800)], 0x1000), Some(0x3000));
    assert_eq!(kept(&[(0, 0x1800), (0x1900, 0x800)], 0x1000), Some(0x3000));
    assert_eq!(kept(&[(0x1538, 0x0ac8)], 0x1000), Some(0x1000));
    assert_eq!(kept(&[(0x1538, 0x0ac9)], 0x1000), Some(0x2000));
    assert_eq!(
        kept(&[(0, 0x1800), (0x10000, 0x800)], 0x10000),
        Some(0x20000)
    );
    assert_eq!(kept(&[(0, 0)], 0x1000), Some(0));
    assert_eq!(kept(&[(0, 1)], 0), None);
    assert_eq!(kept(&[], 0), None);
    assert_eq!(kept(&[], 0x1000), Some(0));
    assert_eq!(kept(&[(u64::MAX, 1)], 0x1000), None);
}

#[test]
fn a_kernel_release_names_whether_its_loader_maps_the_page_of_a_segment_of_length_zero() {
    for release in [
        "6.12.115-140.213.amzn2023.aarch64",
        "6.7.0",
        "6.7-rc1",
        "7.0.0",
        "6.6.92",
        "6.6.164-generic",
        "6.1.140",
        "6.1.194-1.amzn2023",
    ] {
        assert_eq!(empty_page(release), Some(false), "{release:?}");
    }
    for release in [
        "6.6.91",
        "6.6.87",
        "6.6",
        "6.1.139",
        "6.1.0-rc3",
        "6.5.13",
        "6.2.16",
        "5.15.227",
        "5.10.0-28-arm64",
    ] {
        assert_eq!(empty_page(release), Some(true), "{release:?}");
    }
    for release in [
        "",
        "6",
        "6.",
        ".7",
        "6.x",
        "x.7",
        "+6.7",
        "6.99999999999",
        "6.6.",
        "6.6.x",
    ] {
        assert_eq!(empty_page(release), None, "{release:?}");
        assert_eq!(kept(&[(0, 0x1800)], 0x1000, release), None, "{release:?}");
    }
}

#[test]
fn an_image_is_outsized_where_its_span_exceeds_the_limit() {
    let image = |span_kib| Image {
        sizes: Sizes {
            kept_kib: 20_480,
            span_kib,
        },
        page_kib: 4,
    };
    let limit = 25_000;
    assert!(image(30_720).outsized(limit));
    assert!(image(25_001).outsized(limit));
    assert!(!image(25_000).outsized(limit));
    assert!(image(u64::MAX).outsized(limit));
    assert!(!image(20_480).outsized(20_480));
    assert!(image(20_480).outsized(20_479));
}

#[test]
fn a_segment_of_length_zero_keeps_a_page_at_an_unaligned_start_below_a_cutoff_alone() {
    let (aligned, unaligned) = ([(0x2000, 0)], [(0x1538, 0)]);
    let between = [(0, 0x1800), (0x2538, 0), (0x10000, 0x800)];
    let shared = [(0, 0x1800), (0x1900, 0), (0x1a00, 0x800)];
    for (below, from) in [
        ("6.6.91", "6.6.92"),
        ("6.1.139", "6.1.140"),
        ("6.6", "6.7"),
        ("5.15.227", "6.12.115-140.213.amzn2023.aarch64"),
    ] {
        assert_eq!(kept(&unaligned, 0x1000, below), Some(0x1000), "{below}");
        assert_eq!(kept(&unaligned, 0x1000, from), Some(0), "{from}");
        assert_eq!(kept(&between, 0x1000, below), Some(0x4000), "{below}");
        assert_eq!(kept(&between, 0x1000, from), Some(0x3000), "{from}");
        for release in [below, from] {
            assert_eq!(kept(&aligned, 0x1000, release), Some(0), "{release}");
            assert_eq!(kept(&shared, 0x1000, release), Some(0x3000), "{release}");
        }
    }
}

/// In `far`, the final segment starts 256 MiB above the first. The gap counts in `span`, and
/// `kept` counts the six pages the segments cover.
#[test]
fn the_span_runs_from_the_lowest_segment_s_page_to_the_furthest_segment_s_page_end() {
    assert_eq!(
        span(&[(0, 0x1800), (0x10000, 0x800)], 0x1000),
        Some(0x11000)
    );
    assert_eq!(
        span(&[(0x10000, 0x800), (0, 0x1800)], 0x1000),
        Some(0x11000)
    );
    assert_eq!(
        span(&[(0x1000, 0x20000), (0x2000, 0x800)], 0x1000),
        Some(0x20000)
    );
    assert_eq!(
        span(&[(0, 0x1800), (0x10000, 0x800)], 0x10000),
        Some(0x20000)
    );
    assert_eq!(
        span(&[(0x1538, 0x100), (0x1_0000, 4)], 0x4000),
        Some(0x1_4000)
    );
    assert_eq!(
        span(&[(0x1_1538, 0x100), (0x2_0000, 0)], 0x10000),
        Some(0x10000)
    );
    assert_eq!(span(&[(0x1538, 0x0ac8)], 0x1000), Some(0x1000));
    assert_eq!(
        span(&[(0x1538, 0x100), (0x1000_0000, 4)], 0x1000),
        Some(0x1000_0000)
    );
    assert_eq!(span(&[(0, 0x1800), (0x40000, 0)], 0x1000), Some(0x40000));
    assert_eq!(span(&[(0, 0x1800), (0x40001, 0)], 0x1000), Some(0x41000));
    let far = [
        (0, 0x660),
        (0x10000, 0x22c),
        (0x20000, 0xfc),
        (0x3fdc0, 0x270),
        (0x1000_0000, 4),
    ];
    assert_eq!(span(&far, 0x1000), Some(0x1000_1000));
    assert_eq!(kept(&far, 0x1000, "6.12.0"), Some(0x6000));
    assert_eq!(span(&[], 0x1000), None);
    assert_eq!(span(&[(0, 1)], 0), None);
    assert_eq!(span(&[(u64::MAX, 1)], 0x1000), None);
    assert_eq!(span(&[(0, u64::MAX)], 0x1000), None);
}

const BASE: Sizes = Sizes {
    kept_kib: 24_156,
    span_kib: 24_296,
};

fn paged(kept_kib: u64, span_kib: u64, page_kib: u64) -> Image {
    Image {
        sizes: Sizes { kept_kib, span_kib },
        page_kib,
    }
}

#[test]
fn a_limit_moves_by_the_larger_difference_of_the_image_s_two_extents() {
    let sizes = |kept_kib, span_kib| paged(kept_kib, span_kib, 4);
    let base = sizes(BASE.kept_kib, BASE.span_kib);
    assert_eq!(moved(25_000, &base, BASE, 0), Ok(25_000));
    assert_eq!(moved(25_000, &sizes(24_588, 24_680), BASE, 0), Ok(25_432));
    assert_eq!(moved(25_000, &sizes(24_166, 24_796), BASE, 0), Ok(25_500));
    assert_eq!(moved(32_000, &sizes(20_000, 20_200), BASE, 256), Ok(27_648));
    assert_eq!(moved(21_500, &sizes(43_012, 43_112), BASE, 0), Ok(40_356));
    assert_eq!(moved(500, &sizes(23_556, 24_296), BASE, 0), Ok(500));
    assert_eq!(moved(21_500, &sizes(24_156, 100), BASE, 0), Ok(21_500));
    assert_eq!(
        moved(24_000, &sizes(100, 200), BASE, 0),
        Err(Unmoved::Range)
    );
    assert_eq!(moved(25_000, &base, BASE, 25_000), Ok(0));
    assert_eq!(moved(25_000, &base, BASE, 25_001), Err(Unmoved::Range));
    let same = Sizes {
        kept_kib: 8,
        span_kib: 8,
    };
    let top = (1 << 54) - 4;
    assert_eq!(moved(top, &sizes(8, 8), same, 0), Ok(top));
    assert_eq!(moved(top + 1, &sizes(8, 8), same, 0), Err(Unmoved::Range));
    assert_eq!(moved(top + 1, &sizes(8, 8), same, 4), Ok(top));
    assert_eq!(moved(1 << 54, &sizes(8, 8), same, 0), Err(Unmoved::Range));
    assert_eq!(moved(u64::MAX, &sizes(8, 8), same, 0), Err(Unmoved::Range));
    assert_eq!(
        moved(u64::MAX, &sizes(12, 12), same, 0),
        Err(Unmoved::Range)
    );
    assert_eq!(
        moved(top, &sizes(8, 8), same, u64::MAX),
        Err(Unmoved::Range)
    );
    assert_eq!(moved(top, &paged(8, 8, 0), same, 0), Err(Unmoved::Range));
}

#[test]
fn a_span_that_grew_past_the_surplus_above_the_kept_pages_moves_no_limit() {
    let sizes = |kept_kib, span_kib| paged(kept_kib, span_kib, 4);
    assert_eq!(moved(25_000, &sizes(24_156, 25_320), BASE, 0), Ok(26_024));
    assert_eq!(
        moved(25_000, &sizes(24_156, 25_321), BASE, 0),
        Err(Unmoved::Surplus(1_025))
    );
    assert_eq!(moved(25_000, &sizes(23_132, 24_296), BASE, 0), Ok(25_000));
    assert_eq!(
        moved(25_000, &sizes(23_131, 24_296), BASE, 0),
        Err(Unmoved::Surplus(1_025))
    );
    assert_eq!(
        moved(25_000, &sizes(24_156, 25_321), BASE, 25_001),
        Err(Unmoved::Surplus(1_025))
    );
    let apart = Sizes {
        kept_kib: u64::MAX,
        span_kib: 0,
    };
    assert_eq!(
        moved(25_000, &sizes(0, u64::MAX), apart, 0),
        Err(Unmoved::Surplus((1 << 65) - 2))
    );
    assert_eq!(
        moved(32_000, &paged(24_192, 25_344, 64), BASE, 0),
        Ok(33_088)
    );
    assert_eq!(
        moved(32_000, &paged(24_192, 25_408, 64), BASE, 0),
        Err(Unmoved::Surplus(1_076))
    );
    let said = Unmoved::Surplus(1_025).to_string();
    assert!(
        said.starts_with("the image's span grew 1025 KiB more"),
        "{said}"
    );
    let bound = "The bound on that room is 1024 KiB, before the limit is rounded up to the host's \
                 page";
    assert!(said.ends_with(bound), "{said}");
}

#[test]
fn a_start_of_an_image_past_the_surplus_is_refused_with_both_bases_and_both_extents() {
    let (document, _) = document(NAME);
    let row = document.rows().next().expect("the file holds a row");
    let recorded = whole(row, "address_space").expect("a limited row");
    let room = Room {
        base: BASE,
        headroom: 256,
    };
    assert_eq!(
        room.limited(row, 0, &paged(24_160, 25_324, 4)),
        Ok(recorded + 1_028)
    );
    let refused = room.limited(row, 256, &paged(24_160, 25_328, 4));
    let said = refused.expect_err("a span 1,028 KiB past the kept pages' growth");
    for part in [
        text_of(row, "id"),
        "Sizes { kept_kib: 24156, span_kib: 24296 }",
        "Sizes { kept_kib: 24160, span_kib: 25328 }",
        "at pages of 4 KiB, less 256 KiB",
        "grew 1028 KiB more",
    ] {
        assert!(said.contains(part), "{part}: {said}");
    }
    assert_eq!(room.limit(row, AddressSpace::Unlimited), None);
}

#[test]
fn a_moved_limit_is_a_whole_number_of_the_host_s_pages() {
    let paged = |page_kib| paged(24_192, 24_320, page_kib);
    assert_eq!(moved(25_000, &paged(4), BASE, 0), Ok(25_036));
    assert_eq!(moved(25_000, &paged(16), BASE, 0), Ok(25_040));
    assert_eq!(moved(25_000, &paged(64), BASE, 0), Ok(25_088));
    assert_eq!(moved(25_052, &paged(64), BASE, 0), Ok(25_088));
    assert_eq!(moved(25_053, &paged(64), BASE, 0), Ok(25_152));
    assert_eq!(moved(25_308, &paged(64), BASE, 256), Ok(25_088));
    assert_eq!(moved(25_309, &paged(64), BASE, 256), Ok(25_152));
}

#[test]
fn a_reduced_limit_is_below_the_full_limit_by_the_reduction_in_whole_pages() {
    let paged = |page_kib| paged(24_192, 24_320, page_kib);
    assert_eq!(moved(25_000, &paged(4), BASE, 1), Ok(25_032));
    assert_eq!(moved(25_000, &paged(4), BASE, 4), Ok(25_032));
    assert_eq!(moved(25_000, &paged(4), BASE, 5), Ok(25_028));
    assert_eq!(moved(25_052, &paged(64), BASE, 1), Ok(25_024));
    assert_eq!(moved(25_052, &paged(64), BASE, 64), Ok(25_024));
    assert_eq!(moved(25_052, &paged(64), BASE, 65), Ok(24_960));
    assert_eq!(moved(25_053, &paged(64), BASE, 32), Ok(25_088));
}

/// `moved` checks the range of the page-rounded limit, so an intermediate sum above `u64::MAX`
/// or below zero yields `Ok` where that limit is in range.
#[test]
fn a_moved_limit_is_held_to_its_range_by_its_result() {
    let sizes = |kept_kib, span_kib| paged(kept_kib, span_kib, 4);
    let same = Sizes {
        kept_kib: 8,
        span_kib: 8,
    };
    let limits = [
        moved(u64::MAX, &sizes(12, 12), same, u64::MAX - 1_023),
        moved(u64::MAX, &sizes(8, 8), same, u64::MAX - 3),
        moved(u64::MAX, &sizes(12, 12), same, u64::MAX),
        moved(24_000, &sizes(100, 293), BASE, 0),
        moved(24_000, &sizes(100, 293), BASE, 1),
    ];
    let range = Err(Unmoved::Range);
    assert_eq!(limits, [Ok(1_028), Ok(4), Ok(4), Ok(0), range]);
    let said = Unmoved::Range.to_string();
    assert_eq!(said, "the result is below zero or its bytes leave u64");
}

#[test]
fn a_start_stopped_where_its_exit_its_streams_and_its_tree_all_match() {
    use super::support::Entry;
    let outcome = |stdout: &[u8], stderr: &[u8], exit| Outcome {
        stdout: stdout.to_vec(),
        stderr: stderr.to_vec(),
        exit,
    };
    let tree = |digest: &str| {
        let file = Entry::File(digest.to_owned());
        Snapshot::from([("chaos/ledger.json".to_owned(), file)])
    };
    let (before, same, changed) = (tree("a"), tree("a"), tree("b"));
    assert!(stopped(&outcome(b"", b"", 139), 139, b"", &before, &same));
    assert!(!stopped(&outcome(b"x", b"", 139), 139, b"", &before, &same));
    assert!(!stopped(&outcome(b"", b"x", 139), 139, b"", &before, &same));
    assert!(!stopped(
        &outcome(b"", b"", 139),
        139,
        b"",
        &before,
        &changed
    ));
    let emptied = Snapshot::new();
    assert!(!stopped(
        &outcome(b"", b"", 139),
        139,
        b"",
        &before,
        &emptied
    ));
    assert!(!stopped(&outcome(b"", b"", 1), 139, b"", &before, &same));
    let lost = outcome(b"", b"lost\n", 127);
    assert!(stopped(&lost, 127, b"lost\n", &before, &same));
    assert!(!stopped(&lost, 127, b"", &before, &same));
}

fn room_span(text: &str) -> std::ops::Range<usize> {
    let at = text.len() - text.trim_start_matches([' ', '\t', '\n', '\r']).len();
    let spans = json::member_spans(text, at).expect("the file is a JSON object");
    let mut found = spans
        .into_iter()
        .filter(|(key, _)| key.to_str() == Some("tool_room"));
    match (found.next(), found.next()) {
        (Some((_, value)), None) => value,
        _ => panic!("the file holds tool_room once"),
    }
}

#[test]
fn a_tool_room_of_other_members_or_sizes_is_refused() {
    let (held, rows) = document(NAME);
    for (architecture, kept_kib, span_kib) in
        [("aarch64", 24_156, 24_296), ("x86_64", 23_828, 23_828)]
    {
        let room = Room::read(&held, architecture).expect("the committed tool_room reads");
        let base = Sizes { kept_kib, span_kib };
        assert_eq!((room.base, room.headroom), (base, 256), "{architecture}");
    }
    let absent = Room::read(&held, "riscv64");
    assert_eq!(
        absent.map(|room| room.base),
        Err("tool_room holds no sizes for riscv64".to_owned())
    );
    let read = |text: &str, room: &str, architecture: &str| {
        let value = room_span(text);
        let altered = format!("{}{room}{}", &text[..value.start], &text[value.end..]);
        let read = Document::read(NAME, &altered, rows).expect("the altered file reads");
        Room::read(&read, architecture)
    };
    let members = "\"base_kept_kib\": 24156, \"base_span_kib\": 24296, \"headroom_kib\": 256";
    let other = "\"x86_64\": {\"base_kept_kib\": 20000, \"base_span_kib\": 20004, \
                 \"headroom_kib\": 128}";
    let first = |sizes: &str| format!("{{\"aarch64\": {sizes}, {other}}}");
    let with = |old: &str, new: &str| first(&format!("{{{}}}", members.replace(old, new)));
    let shifted = format!("\n \t\r\n{TEXT}");
    for text in [TEXT, shifted.as_str()] {
        let same = read(text, &with("256", "256"), "aarch64").expect("the first sizes read");
        assert_eq!((same.base, same.headroom), (BASE, 256));
        let second = read(text, &with("256", "256"), "x86_64").expect("the second sizes read");
        let sizes = Sizes {
            kept_kib: 20_000,
            span_kib: 20_004,
        };
        assert_eq!((second.base, second.headroom), (sizes, 128));
    }
    let level = read(TEXT, &with("24296", "24156"), "aarch64");
    let level = level.expect("a span of the kept pages reads");
    assert_eq!(level.base.span_kib, level.base.kept_kib);
    for (room, fault) in [
        (
            with("256", "256, \"\\ud800\": 1"),
            "the members of tool_room's aarch64 are",
        ),
        (
            with("256", "256, \"spare\": 1"),
            "the members of tool_room's aarch64 are",
        ),
        (
            first("{\"base_span_kib\": 24296, \"base_kept_kib\": 24156, \"headroom_kib\": 256}"),
            "the members of tool_room's aarch64 are",
        ),
        (
            with("\"base_span_kib\": 24296, ", ""),
            "the members of tool_room's aarch64 are",
        ),
        (
            with("24156", "0"),
            "aarch64's base_kept_kib as no whole number",
        ),
        (
            with("24296", "0"),
            "aarch64's base_span_kib as no whole number",
        ),
        (
            with("256", "-1"),
            "aarch64's headroom_kib as no whole number",
        ),
        (
            with("24296", "24155"),
            "aarch64's base_span_kib below its base_kept_kib",
        ),
        (
            first("[24156, 24296, 256]"),
            "tool_room holds aarch64 as no object",
        ),
        (
            format!(
                "{{\"aarch64\": {{{members}}}, \"x86_64\": {{{}}}}}",
                members.replace("24156", "0")
            ),
            "x86_64's base_kept_kib as no whole number",
        ),
        ("[24156, 24296, 256]".to_owned(), "as an object"),
        (format!("{{{members}}}"), "the members of tool_room are"),
        (
            format!("{{\"aarch64\": {{{members}}}}}"),
            "the members of tool_room are",
        ),
        (
            format!("{{{other}, \"aarch64\": {{{members}}}}}"),
            "the members of tool_room are",
        ),
        (
            format!("{{\"aarch64\": {{{members}}}, {other}, \"riscv64\": {{{members}}}}}"),
            "the members of tool_room are",
        ),
    ] {
        for architecture in ARCHITECTURES {
            let refused = read(TEXT, &room, architecture);
            assert!(
                refused.as_ref().is_err_and(|said| said.contains(fault)),
                "{architecture}, {room}: {refused:?}"
            );
        }
    }
}

#[test]
fn an_image_s_listing_gives_its_two_extents_at_the_host_s_page_under_the_kernel_s_release() {
    let listing = |kind: &str, loads: &[(u64, u64, u64)]| {
        let mut text = format!(
            "\nElf file type is {kind}\nThere are {} program headers, starting at offset 64\n\n\
             Program Headers:\n",
            loads.len() + 1
        );
        text.push_str("  Type  Offset  VirtAddr  PhysAddr  FileSiz  MemSiz  Flg Align\n");
        text.push_str(
            "  PHDR  0x000040 0x0000000000000040 0x0000000000000040 0x000230 0x000230 R  0x8\n",
        );
        for (start, file, length) in loads {
            let physical = start + 0x20_0000;
            text.push_str(&format!(
                "  LOAD  {start:#08x} {start:#018x} {physical:#018x} {file:#08x} {length:#08x} R E \
                 0x10000\n"
            ));
        }
        text.push_str("\n Section to Segment mapping:\n");
        text
    };
    const PIE: &str = "DYN (Position-Independent Executable file)";
    let loads = [
        (0, 0x1800, 0x1800),
        (0x2538, 0, 0),
        (0x10000, 0x400, 0x1800),
    ];
    let sizes = |page, release| {
        let read = Image::read(&listing(PIE, &loads), page, release).expect("the listing reads");
        (read.sizes.kept_kib, read.sizes.span_kib, read.page_kib)
    };
    assert_eq!(sizes(0x1000, "6.6.92"), (16, 72, 4));
    assert_eq!(sizes(0x1000, "6.6.91"), (20, 72, 4));
    assert_eq!(sizes(0x4000, "6.6.92"), (32, 80, 16));
    assert_eq!(sizes(0x10000, "6.6.92"), (128, 128, 64));
    let level = Image::read(&listing(PIE, &[(0x1538, 0xac8, 0xac8)]), 0x1000, "6.12.0");
    let level = level.expect("one segment reads");
    assert_eq!((level.sizes.kept_kib, level.sizes.span_kib), (4, 4));
    assert!(!level.outsized(4));
    assert!(level.outsized(3));

    let good = listing(PIE, &[(0, 0x1800, 0x1800), (0x10000, 0x400, 0x1800)]);
    let second = "0x0000000000010000 0x0000000000210000 0x000400 0x001800";
    assert_eq!(good.matches(second).count(), 1);
    let line = |start: &str, file: &str, length: &str| {
        good.replace(second, &format!("{start} {start} {file} {length}"))
    };
    let (top, high) = ("0xfffffffffffff000", "0xfffffffffffff538");
    let below = "starts below the end of the segment before it";
    for (text, page, release, fault) in [
        (
            listing("EXEC (Executable file)", &loads),
            0x1000,
            "6.12.0",
            "the file types [\"EXEC (Executable file)\"]",
        ),
        (
            format!("{good}Elf file type is {PIE}\n"),
            0x1000,
            "6.12.0",
            "the file types [\"DYN ",
        ),
        (
            good.replace("Elf file type is ", "Elf file kind is "),
            0x1000,
            "6.12.0",
            "the file types []",
        ),
        (
            line("0x0000000000001000", "0x000400", "0x000800"),
            0x1000,
            "6.12.0",
            below,
        ),
        (
            line("0x00000000000017ff", "0x000000", "0x000000"),
            0x1000,
            "6.12.0",
            below,
        ),
        (
            listing(PIE, &[(0x10000, 0x400, 0x800), (0, 0x1800, 0x1800)]),
            0x1000,
            "6.12.0",
            below,
        ),
        (
            line("0x0000000000010000", "0x000801", "0x000800"),
            0x1000,
            "6.12.0",
            "holds more file bytes than memory",
        ),
        (
            listing(PIE, &[(0, 0, 0x1800), (0x10000, 0x400, 0x800)]),
            0x1000,
            "6.12.0",
            "the first segment, holds no file bytes",
        ),
        (
            listing(PIE, &[]),
            0x1000,
            "6.12.0",
            "the listing holds no LOAD segment",
        ),
        (
            line("10000", "0x000400", "0x000800"),
            0x1000,
            "6.12.0",
            "holds no hexadecimal number as word 2",
        ),
        (
            line("0x0000000000010000", "0x+00400", "0x000800"),
            0x1000,
            "6.12.0",
            "holds no hexadecimal number as word 4",
        ),
        (
            line("0x0000000000010000", "0x000400", "0x"),
            0x1000,
            "6.12.0",
            "holds no hexadecimal number as word 5",
        ),
        (
            line("0x0000000000010000", "0x000400", ""),
            0x1000,
            "6.12.0",
            "holds no hexadecimal number as word 5",
        ),
        (
            line(top, "0x000400", "0x001000"),
            0x1000,
            "6.12.0",
            "ends past the range of u64",
        ),
        (
            line(top, "0x000400", "0x000800"),
            0x1000,
            "6.12.0",
            "the image's kept pages at pages of 4096 bytes",
        ),
        (
            line(high, "0x000000", "0x000000"),
            0x1000,
            "6.12.0",
            "the image's span at pages of 4096 bytes",
        ),
        (
            line(high, "0x000000", "0x000000"),
            0x1000,
            "6.6.91",
            "the image's kept pages at pages of 4096 bytes",
        ),
        (good.clone(), 0, "6.12.0", "a page of 0 bytes"),
        (good.clone(), 1000, "6.12.0", "a page of 1000 bytes"),
        (
            good.clone(),
            0x1000,
            "6.x",
            "\"6.x\" names no kernel release",
        ),
        (
            good.clone(),
            0x1000,
            "6.7\n6.6.91",
            "\"6.7\\n6.6.91\" names no kernel release",
        ),
    ] {
        let refused = Image::read(&text, page, release).map(|read| read.sizes);
        assert!(
            refused.as_ref().is_err_and(|said| said.contains(fault)),
            "{fault}: {refused:?}"
        );
    }
}

const LISTING: &str = concat!(
    "\n",
    "Elf file type is DYN (Position-Independent Executable file)\n",
    "Entry point 0x139180\n",
    "There are 12 program headers, starting at offset 64\n",
    "\n",
    "Program Headers:\n",
    "  Type           Offset   VirtAddr           PhysAddr           FileSiz  MemSiz   Flg Align\n",
    "  PHDR           0x000040 0x0000000000000040 0x0000000000000040 0x0002a0 0x0002a0 R   0x8\n",
    "  INTERP         0x0002e0 0x00000000000002e0 0x00000000000002e0 0x00001b 0x00001b R   0x1\n",
    "      [Requesting program interpreter: /lib/ld-linux-aarch64.so.1]\n",
    "  LOAD           0x000000 0x0000000000000000 0x0000000000000000 0x10f940 0x10f940 R   0x10000\n",
    "  LOAD           0x110000 0x0000000000110000 0x0000000000110000 0x10c4d64 0x10c4d64 R E 0x10000\n",
    "  LOAD           0x11e0000 0x00000000011e0000 0x00000000011e0000 0x5c6040 0x5c6040 R   0x10000\n",
    "  LOAD           0x17aaca8 0x00000000017baca8 0x00000000017baca8 0x0df640 0x0df7b8 RW  0x10000\n",
    "  DYNAMIC        0x187e920 0x000000000188e920 0x000000000188e920 0x000210 0x000210 RW  0x8\n",
    "  NOTE           0x0002fc 0x00000000000002fc 0x00000000000002fc 0x000044 0x000044 R   0x4\n",
    "  TLS            0x17aaca8 0x00000000017baca8 0x00000000017baca8 0x000078 0x000110 R   0x8\n",
    "  GNU_EH_FRAME   0x13e38d8 0x00000000013e38d8 0x00000000013e38d8 0x03eff4 0x03eff4 R   0x4\n",
    "  GNU_STACK      0x000000 0x0000000000000000 0x0000000000000000 0x000000 0x000000 RW  0x10\n",
    "  GNU_RELRO      0x17aaca8 0x00000000017baca8 0x00000000017baca8 0x0d5358 0x0d5358 R   0x1\n",
    "\n",
    " Section to Segment mapping:\n",
    "  Segment Sections...\n",
    "   00     \n",
    "   01     .interp \n",
);

#[test]
fn a_listing_cut_short_of_its_announced_program_headers_is_refused() {
    let read = |text: &str| Image::read(text, 0x1000, "6.12.0").map(|read| read.sizes);
    let whole = Sizes {
        kept_kib: 25_076,
        span_kib: 25_196,
    };
    assert_eq!(read(LISTING), Ok(whole));
    let until = |mark: &str| {
        let at = LISTING.find(mark).expect("the listing holds the mark");
        LISTING[..at + mark.len()].to_owned()
    };
    assert_eq!(read(&until("0x0d5358 0x0d5358 R   0x1\n\n")), Ok(whole));
    assert_eq!(read(&until("0x0d5358 0x0d5358 R   0x1\n")), Ok(whole));
    let announced = "There are 12 program headers, starting at offset 64\n";
    for (text, fault) in [
        (
            until("0x10f940 0x10f940 R   0x10000\n"),
            "the listing announces 12 program headers and holds 3 of their lines",
        ),
        (
            until("0x0df640 0x0df7b8 RW  0x10000\n"),
            "the listing announces 12 program headers and holds 6 of their lines",
        ),
        (
            until("  GNU_RELRO      0x17aaca8 0x00000000017baca8"),
            "the listing ends inside its program headers",
        ),
        (
            until("Entry point 0x139180\n"),
            "the listing announces its program headers 0 times",
        ),
        (
            format!("{LISTING}{announced}"),
            "the listing announces its program headers 2 times",
        ),
        (
            LISTING.replace("There are 12 ", "There are +12 "),
            "the listing announces \"+12\" program headers, which is no count",
        ),
        (
            LISTING.replace("There are 12 ", "There are  "),
            "the listing announces \"\" program headers, which is no count",
        ),
        (
            LISTING.replace("There are 12 ", "There are 13 "),
            "the listing announces 13 program headers and holds 12 of their lines",
        ),
        (
            LISTING.replace("There are 12 ", "There are 11 "),
            "the listing announces 11 program headers and holds 12 of their lines",
        ),
        (
            until(announced),
            "the listing holds the line \"Program Headers:\" 0 times",
        ),
        (
            format!("{LISTING}Program Headers:\n"),
            "the listing holds the line \"Program Headers:\" 2 times",
        ),
        (
            until("Program Headers:\n"),
            "the listing's program headers have no column heading",
        ),
        (
            LISTING.replace("  Type           Offset", "  Kind           Offset"),
            "the listing's program headers have no column heading",
        ),
    ] {
        assert_eq!(read(&text), Err(fault.to_owned()), "{text}");
    }
}

#[test]
fn a_readelf_that_stalls_is_killed_at_its_deadline_and_named() {
    let parent = fs::canonicalize(scratch_root()).expect("the scratch root resolves");
    let kept = fresh(&parent, "chaos-recorded-");
    let (stand_in, record) = (kept.join("readelf"), kept.join("pid"));
    let script = format!(
        "#!/bin/sh\necho \"$$\" > '{0}.tmp' && mv '{0}.tmp' '{0}'\nexec sleep 30\n",
        record.display()
    );
    executable(&stand_in, &script);
    let begun = Instant::now();
    let refused = listed(stand_in.as_os_str(), "-lW", Duration::from_secs(1));
    let took = begun.elapsed();
    let pid = process_id(&record);
    let gone = !alive(pid);
    fs::remove_dir_all(&kept).expect("the case's directory is removed");
    let binary = env!("CARGO_BIN_EXE_kestrike-tools");
    let named = format!(
        "{} -lW {binary}: the program has not ended within 1s: ",
        stand_in.display()
    );
    let said = refused.expect_err("a stalled readelf gives no listing");
    assert!(said.starts_with(&named), "{said}");
    assert!(gone, "the stand-in {pid} is reaped");
    assert!(took < Duration::from_secs(20), "{took:?}");
}

#[test]
fn a_readelf_that_floods_a_stream_or_fails_is_refused_by_name() {
    let parent = fs::canonicalize(scratch_root()).expect("the scratch root resolves");
    let kept = fresh(&parent, "chaos-recorded-");
    let stand_in = |name: &str, script: &str| {
        let path = kept.join(name);
        executable(&path, script);
        path
    };
    let flood = stand_in("flood", "#!/bin/sh\nexec yes\n");
    let fails = stand_in("fails", "#!/bin/sh\necho lost >&2\nexit 3\n");
    let lists = stand_in("lists", "#!/bin/sh\nprintf '%s\\n' \"$@\"\n");
    let run = |path: &std::path::Path| listed(path.as_os_str(), "-dW", Duration::from_secs(60));
    let (flooded, failed, gave) = (run(&flood), run(&fails), run(&lists));
    fs::remove_dir_all(&kept).expect("the case's directory is removed");
    let binary = env!("CARGO_BIN_EXE_kestrike-tools");
    let named = |path: &std::path::Path| format!("{} -dW {binary}: ", path.display());
    let over = format!("{}a stream holds more than {LISTED} bytes: ", named(&flood));
    let flooded = flooded.expect_err("a flooded stream gives no listing");
    assert!(flooded.starts_with(&over), "{flooded}");
    let ended = format!(
        "{}the program ended by exit status: 3: lost\n",
        named(&fails)
    );
    assert_eq!(failed, Err(ended));
    assert_eq!(gave, Ok(format!("-dW\n{binary}\n")));
}
