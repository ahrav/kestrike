//! For each eligible row of `judges_limit_command_recorded.json`, the replay starts the built
//! judge tool
//! as `<binary> <tree> <tool> <arguments>` from the tree's top under an address space limit, and
//! compares standard output, standard error, the exit status and the receipt with what the
//! frozen script gave under the limit the row's `start` names in kibibytes.
//!
//! The tool's image holds address space the script never held, and its size follows the build's
//! profile and the tools the binary carries. The address space limit applies both to the initial
//! mapping at `execve` and to the pages that remain mapped. [`span`] counts the initial mapping
//! of a position-independent image: from the first segment's start rounded down to a page
//! boundary to the furthest segment's end rounded up to a page boundary. [`kept`] counts the
//! pages of the `LOAD` segments that remain mapped. The file's `tool_room` holds
//! `base_kept_kib` and `base_span_kib`, the two sizes of the image the rows were checked
//! against, and `headroom_kib`, all in kibibytes. [`Room::limit`] adds the larger of the two
//! signed size differences to the row's limit: the built image's kept pages less
//! `base_kept_kib`, and its span less `base_span_kib`. For each size, the adjusted limit
//! preserves at least the room above that size that the row had on the base image.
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
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::Write as _;
use std::os::unix::ffi::OsStringExt as _;
use std::os::unix::process::ExitStatusExt as _;
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use kestrike_tools::json::{self, Object, Value};

use super::command::{ENVIRONMENT, TOOLS};
use super::judges::{now, receipt};
use super::roots::{end, read, stream};
use super::support::{
    COMMIT, Document, Outcome, PYTHON, Part, Snapshot, Tree, array, document, items_of, object,
    snapshot, string, text_of, with_exit, with_text,
};
use crate::scratch_support::executable_on;

const NAME: &str = "judges_limit_command_recorded.json";

/// The recorded file's text, which the case on its `tool_room` alters.
const TEXT: &str = include_str!("judges_limit_command_recorded.json");

/// The rows the frozen script gave with files planted beside the judge.
const HASHER: &str = include_str!("judges_hasher_rows.json");

/// The locale archive the C library maps on a host that holds one.
const ARCHIVE: &str = "/usr/lib/locale/locale-archive";

/// The replay treats a tool still running after 120 seconds as hung.
const LIMIT: Duration = Duration::from_secs(120);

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
    pub(super) kept: u64,
    /// The span `execve` maps with the image's first segment, as [`span`] counts it.
    pub(super) span: u64,
}

/// The `LOAD` segments of the built tool image, as `readelf -lW` lists them.
pub(super) struct Image {
    /// The sum of `p_memsz` across the disjoint segments in bytes, a lower bound on the address
    /// space the image needs at its start.
    pub(super) segments: u64,
    /// The image's two extents at the host's page size.
    pub(super) sizes: Sizes,
}

impl Image {
    /// `outsized` returns whether the image exceeds `limit` bytes at `execve`, by the sum of its
    /// segments or by the span of its first mapping.
    pub(super) fn outsized(&self, limit: u64) -> bool {
        self.segments > limit || self.sizes.span.saturating_mul(1024) > limit
    }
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
/// segment a start and a length in ascending order, a page two segments share counted once and
/// the pages between two segments left out. It gives `None` for a `page` of zero and where a
/// sum leaves the range of `u64`.
fn kept(loads: &[(u64, u64)], page: u64, empty_page: bool) -> Option<u64> {
    if page == 0 {
        return None;
    }
    let (mut covered, mut bytes) = (0u64, 0u64);
    for &(start, length) in loads {
        let first = start.checked_div(page)?.checked_mul(page)?;
        let end = start
            .checked_add(length)?
            .div_ceil(page)
            .checked_mul(page)?;
        let first = first.max(covered);
        if (length > 0 || empty_page) && end > first {
            bytes = bytes.checked_add(end - first)?;
            covered = end;
        }
    }
    Some(bytes)
}

fn span(loads: &[(u64, u64)], page: u64) -> Option<u64> {
    let &(lowest, _) = loads.first()?;
    let first = lowest.checked_div(page)?.checked_mul(page)?;
    let mut furthest = 0u64;
    for &(start, length) in loads {
        furthest = furthest.max(start.checked_add(length)?);
    }
    let end = furthest.div_ceil(page).checked_mul(page)?;
    end.checked_sub(first)
}

/// `image` reads the segments of the built tool image once for the test process.
///
/// # Panics
///
/// `image` panics where `readelf` does not start or fails, where a `LOAD` line holds no
/// hexadecimal address or size, where a segment starts below the end of the one before it,
/// where the listing holds no segment with a size above zero, and where the host names no page
/// size above zero.
pub(super) fn image() -> &'static Image {
    static IMAGE: OnceLock<Image> = OnceLock::new();
    IMAGE.get_or_init(|| {
        let result = Command::new("readelf")
            .args(["-lW", env!("CARGO_BIN_EXE_kestrike-tools")])
            .env("LC_ALL", "C")
            .output()
            .expect("read the image headers");
        assert!(result.status.success(), "{result:?}");
        let listing = String::from_utf8(result.stdout).expect("readelf writes text");
        let kinds: Vec<&str> = listing
            .lines()
            .filter_map(|line| line.strip_prefix("Elf file type is "))
            .collect();
        let independent = matches!(kinds.as_slice(), [kind] if kind.starts_with("DYN "));
        assert!(
            independent,
            "the tool image is one position-independent executable: {kinds:?}"
        );
        let (mut loads, mut end, mut segments) = (Vec::new(), 0u64, 0u64);
        for line in listing.lines() {
            let words: Vec<_> = line.split_ascii_whitespace().collect();
            if words.first() != Some(&"LOAD") {
                continue;
            }
            let hex = |at: usize| {
                let digits = words.get(at).and_then(|word| word.strip_prefix("0x"));
                let read = digits.and_then(|digits| u64::from_str_radix(digits, 16).ok());
                read.unwrap_or_else(|| panic!("{line:?} holds a hexadecimal number at {at}"))
            };
            let (start, length) = (hex(2), hex(5));
            assert!(start >= end, "{line:?} starts below the segment before it");
            assert!(
                !loads.is_empty() || hex(4) > 0,
                "{line:?}, the first segment, holds file bytes"
            );
            loads.push((start, length));
            end = start.checked_add(length).expect("a segment's end");
            segments = segments.checked_add(length).expect("the segments' sum");
        }
        assert!(segments > 0, "the image holds a LOAD segment");
        // SAFETY: `sysconf` takes one integer and reads no memory of the caller.
        let page =
            u64::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).expect("a page size");
        let release = fs::read_to_string("/proc/sys/kernel/osrelease").expect("a kernel release");
        let empty = empty_page(release.trim_end());
        let empty = empty.unwrap_or_else(|| panic!("{release:?} names a kernel release"));
        let kept = kept(&loads, page, empty).expect("the pages of the image's segments");
        let span = span(&loads, page).expect("the span of the image's segments");
        Image {
            segments,
            sizes: Sizes {
                kept: kept.div_ceil(1024),
                span: span.div_ceil(1024),
            },
        }
    })
}

/// The same-limit replay starts the tool under the input row's limit as [`Room::limit`] moves
/// it for the built image. The headroom case starts it with the named kibibytes less. A separate
/// completion check starts the same input with an unlimited address space.
#[derive(Clone, Copy)]
pub(super) enum AddressSpace {
    Recorded,
    Less(u64),
    Unlimited,
}

/// `moved` gives the kibibytes of a limited start: `recorded`, plus the larger of `image.kept`
/// less `base.kept` and `image.span` less `base.span`, less `less`. `moved` gives `None` where a
/// sum leaves the range of `u64` and where the limit in bytes does.
fn moved(recorded: u64, image: Sizes, base: Sizes, less: u64) -> Option<u64> {
    let grown = |now: u64, then: u64| i128::from(now) - i128::from(then);
    let growth = grown(image.kept, base.kept).max(grown(image.span, base.span));
    let limit = u64::try_from(i128::from(recorded) + growth - i128::from(less)).ok()?;
    limit.checked_mul(1024).map(|_| limit)
}

/// The sizes of the file's `tool_room`, in kibibytes.
#[derive(Clone, Copy, Debug)]
pub(super) struct Room {
    /// The two extents of the image the rows' limits are counted from.
    pub(super) base: Sizes,
    /// The room the starts nearest the image's size keep to spare.
    pub(super) headroom: u64,
}

impl Room {
    /// `read` reads the file's `tool_room`.
    ///
    /// # Errors
    ///
    /// `read` requires an object with exactly these members in order: `base_kept_kib`,
    /// `base_span_kib`, `headroom_kib`. Each is a whole number above zero, and `base_span_kib` is
    /// at least `base_kept_kib`. `read` names the first requirement the file fails.
    fn read(document: &Document) -> Result<Self, String> {
        let held = document.member("tool_room").and_then(object);
        let held = held.ok_or("the file holds its tool_room as an object")?;
        let keys: Vec<&str> = held.iter().filter_map(|(key, _)| key.to_str()).collect();
        const MEMBERS: [&str; 3] = ["base_kept_kib", "base_span_kib", "headroom_kib"];
        if held.iter().count() != MEMBERS.len() || keys != MEMBERS {
            return Err(format!("the members of tool_room are {keys:?} and others"));
        }
        let size = |key: &str| {
            let read = match held.get(key) {
                Some(Value::Integer(size)) => size.to_string().parse::<u64>().ok(),
                _ => None,
            };
            let read = read.filter(|size| *size > 0);
            read.ok_or_else(|| format!("tool_room holds {key} as no whole number above zero"))
        };
        let base = Sizes {
            kept: size("base_kept_kib")?,
            span: size("base_span_kib")?,
        };
        let headroom = size("headroom_kib")?;
        if base.span < base.kept {
            return Err("tool_room holds a base_span_kib below its base_kept_kib".to_owned());
        }
        Ok(Self { base, headroom })
    }

    /// `of` reads the file's `tool_room` and panics with the fault [`Room::read`] names.
    pub(super) fn of(document: &Document) -> Self {
        Self::read(document).unwrap_or_else(|fault| panic!("{fault}"))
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
        let recorded = whole(row, "address_space").expect("a row names its address space limit");
        let sizes = image().sizes;
        let limit = moved(recorded, sizes, self.base, less);
        Some(limit.unwrap_or_else(|| {
            let id = text_of(row, "id");
            panic!(
                "{id}: {recorded} KiB moved from the base {:?} to the image {sizes:?}, less \
                 {less} KiB, is no limit",
                self.base
            )
        }))
    }
}

/// `started` runs the built binary for `row` from the tree's top under the limit `room` gives
/// for `address_space`, which a shell sets ahead of the binary, with the null device as standard
/// input and each output stream as the row's `start` names it: a file beside the tree, a
/// `broken` or a
/// `full` stream, or a `closed` one, which the shell closes ahead of the binary. `started`
/// kills a tool that runs past [`LIMIT`], waits for it and panics. `started` records signal
/// termination as 128 plus the signal number.
fn started(tree: &Tree, row: &Object, room: Room, address_space: AddressSpace) -> Outcome {
    assert_eq!(row.get("cwd").and_then(string), Some("<scratch>"));
    let search = std::env::var_os("PATH").expect("the test process has a search path");
    let kept = tree.root.parent().expect("a tree stands in its scratch");
    let ((stdout, out), (stderr, err)) = (stream(row, kept, "stdout"), stream(row, kept, "stderr"));
    let limit = room.limit(row, address_space);
    let limit = limit.map_or_else(|| "unlimited".to_owned(), |limit| limit.to_string());
    let mut script = format!("ulimit -v {limit} && exec \"$@\"");
    for (number, name) in [(1, "stdout"), (2, "stderr")] {
        if end(row, name) == "closed" {
            script.push_str(&format!(" {number}>&-"));
        }
    }
    let words = items_of(row, "args").iter();
    let mut child = Command::new(executable_on("sh", &search))
        .args(["-c", &script, "sh", env!("CARGO_BIN_EXE_kestrike-tools")])
        .arg(&tree.root)
        .arg(tool_of(row))
        .args(words.map(|word| tree.fill(string(word).expect("an argument is text"))))
        .current_dir(&tree.root)
        .env_clear()
        .envs(environment(row))
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(stderr)
        .spawn()
        .expect("the tool starts");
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
    let code = status
        .code()
        .or_else(|| status.signal().map(|signal| 128 + signal))
        .and_then(|code| u8::try_from(code).ok());
    Outcome {
        stdout: read(out.as_deref()),
        stderr: read(err.as_deref()),
        exit: code.unwrap_or_else(|| panic!("{}: the tool ended by {status}", text_of(row, "id"))),
    }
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
}

impl Observation {
    pub(super) fn run(document: &Document, row: &Object, limit: AddressSpace) -> Self {
        let tree = Tree::build(document, row);
        tree.sources("chaos_judges");
        planted(&tree, row);
        let before = snapshot(&tree.root);
        let result = started(&tree, row, Room::of(document), limit);
        Self {
            tree,
            before,
            result,
        }
    }

    pub(super) fn exit(&self) -> u8 {
        self.result.exit
    }

    pub(super) fn stopped_before_judging(&self, exit: u8, stderr: &[u8]) -> bool {
        self.result.exit == exit
            && self.result.stdout.is_empty()
            && self.result.stderr == stderr
            && snapshot(&self.tree.root) == self.before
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
    assert_eq!(
        kept(&[(0, 0x1800), (0x10000, 0x800)], 0x1000, false),
        Some(0x3000)
    );
    assert_eq!(
        kept(&[(0, 0x1800), (0x40000, 0x800)], 0x1000, false),
        Some(0x3000)
    );
    assert_eq!(
        kept(&[(0, 0x1800), (0x1900, 0x800)], 0x1000, false),
        Some(0x3000)
    );
    assert_eq!(kept(&[(0x1538, 0x0ac8)], 0x1000, false), Some(0x1000));
    assert_eq!(kept(&[(0x1538, 0x0ac9)], 0x1000, false), Some(0x2000));
    assert_eq!(
        kept(&[(0, 0x1800), (0x10000, 0x800)], 0x10000, false),
        Some(0x20000)
    );
    assert_eq!(kept(&[(0, 0)], 0x1000, false), Some(0));
    assert_eq!(kept(&[(0, 1)], 0, false), None);
    assert_eq!(kept(&[], 0, false), None);
    assert_eq!(kept(&[], 0x1000, false), Some(0));
    assert_eq!(kept(&[(u64::MAX, 1)], 0x1000, false), None);
}

#[test]
fn a_kernel_without_the_newer_loader_maps_the_page_of_a_segment_of_length_zero() {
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
    }
    assert_eq!(kept(&[(0x1538, 0)], 0x1000, true), Some(0x1000));
    assert_eq!(kept(&[(0x2000, 0)], 0x1000, true), Some(0));
    assert_eq!(
        kept(&[(0, 0x1800), (0x2538, 0), (0x10000, 0x800)], 0x1000, true),
        Some(0x4000)
    );
    assert_eq!(
        kept(&[(0, 0x1800), (0x1900, 0), (0x1a00, 0x800)], 0x1000, true),
        Some(0x3000)
    );
}

#[test]
fn an_image_is_outsized_by_its_segments_sum_or_by_its_span() {
    let image = |segments, span| Image {
        segments,
        sizes: Sizes { kept: 20_480, span },
    };
    let limit = 25_000 * 1024;
    assert!(image(26_000 * 1024, 26_100).outsized(limit));
    assert!(image(20_000 * 1024, 30_720).outsized(limit));
    assert!(image(20_000 * 1024, 25_001).outsized(limit));
    assert!(!image(20_000 * 1024, 25_000).outsized(limit));
    assert!(image(20_000 * 1024, u64::MAX).outsized(limit));
}

#[test]
fn a_segment_of_length_zero_keeps_no_page_at_any_address() {
    assert_eq!(kept(&[(0x1538, 0)], 0x1000, false), Some(0));
    assert_eq!(
        kept(&[(0, 0x1800), (0x2538, 0), (0x10000, 0x800)], 0x1000, false),
        Some(0x3000)
    );
    assert_eq!(
        kept(&[(0, 0x1800), (0x1900, 0), (0x1a00, 0x800)], 0x1000, false),
        Some(0x3000)
    );
}

/// In `far`, the final segment starts 256 MiB above the first. The gap counts in `span`, and
/// `kept` counts the six pages the segments cover.
#[test]
fn the_span_runs_from_the_first_segment_s_page_to_the_furthest_segment_s_page_end() {
    assert_eq!(
        span(&[(0, 0x1800), (0x10000, 0x800)], 0x1000),
        Some(0x11000)
    );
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
    assert_eq!(kept(&far, 0x1000, false), Some(0x6000));
    assert_eq!(span(&[], 0x1000), None);
    assert_eq!(span(&[(0, 1)], 0), None);
    assert_eq!(span(&[(u64::MAX, 1)], 0x1000), None);
    assert_eq!(span(&[(0, u64::MAX)], 0x1000), None);
}

/// A start's limit is the row's on an image of the base size, follows a larger and a smaller
/// image by their difference, loses what the headroom case takes off, and is none below zero
/// and past the bytes a limit can name.
#[test]
fn a_limit_moves_by_the_larger_difference_of_the_image_s_two_extents() {
    const BASE: Sizes = Sizes {
        kept: 24_156,
        span: 24_296,
    };
    let sizes = |kept, span| Sizes { kept, span };
    assert_eq!(moved(25_000, BASE, BASE, 0), Some(25_000));
    assert_eq!(moved(25_000, sizes(24_588, 24_680), BASE, 0), Some(25_432));
    assert_eq!(moved(25_000, sizes(24_166, 24_796), BASE, 0), Some(25_500));
    assert_eq!(
        moved(32_000, sizes(20_000, 20_200), BASE, 256),
        Some(27_648)
    );
    assert_eq!(moved(21_500, sizes(43_012, 43_112), BASE, 0), Some(40_356));
    assert_eq!(moved(21_500, sizes(100, 24_296), BASE, 0), Some(21_500));
    assert_eq!(moved(21_500, sizes(24_156, 100), BASE, 0), Some(21_500));
    assert_eq!(moved(24_000, sizes(100, 200), BASE, 0), None);
    assert_eq!(moved(25_000, BASE, BASE, 25_001), None);
    let same = sizes(7, 7);
    assert_eq!(moved((1 << 54) - 1, same, same, 0), Some((1 << 54) - 1));
    assert_eq!(moved(1 << 54, same, same, 0), None);
    assert_eq!(moved(u64::MAX, sizes(1, 1), sizes(0, 0), 0), None);
}

#[test]
fn a_tool_room_of_other_members_or_sizes_is_refused() {
    let (held, rows) = document(NAME);
    let room = Room::read(&held).expect("the committed tool_room reads");
    let base = Sizes {
        kept: 24_156,
        span: 24_296,
    };
    assert_eq!((room.base, room.headroom), (base, 256));
    let committed = "\"tool_room\": {\n  \"base_kept_kib\": 24156,\n  \"base_span_kib\": 24296,\n  \
                     \"headroom_kib\": 256\n }";
    assert_eq!(TEXT.matches(committed).count(), 1);
    let members = "\"base_kept_kib\": 24156, \"base_span_kib\": 24296, \"headroom_kib\": 256";
    let with = |old: &str, new: &str| format!("\"tool_room\": {{{}}}", members.replace(old, new));
    for (altered, fault) in [
        (
            with("256", "256, \"\\ud800\": 1"),
            "the members of tool_room",
        ),
        (with("256", "256, \"spare\": 1"), "the members of tool_room"),
        (
            "\"tool_room\": {\"base_span_kib\": 24296, \"base_kept_kib\": 24156, \
             \"headroom_kib\": 256}"
                .to_owned(),
            "the members of tool_room",
        ),
        (
            with("\"base_span_kib\": 24296, ", ""),
            "the members of tool_room",
        ),
        (with("24156", "0"), "base_kept_kib as no whole number"),
        (with("24296", "0"), "base_span_kib as no whole number"),
        (with("256", "-1"), "headroom_kib as no whole number"),
        (
            with("24296", "24155"),
            "a base_span_kib below its base_kept_kib",
        ),
        (
            "\"tool_room\": [24156, 24296, 256]".to_owned(),
            "as an object",
        ),
    ] {
        let text = TEXT.replace(committed, &altered);
        let read = Document::read(NAME, &text, rows).expect("the altered file reads");
        let refused = Room::read(&read);
        assert!(
            refused.as_ref().is_err_and(|said| said.contains(fault)),
            "{altered}: {refused:?}"
        );
    }
}
