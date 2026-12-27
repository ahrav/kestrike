//! The built validator, started as `kestrike-tools <top> chaos-validate-contract`, reads names,
//! arguments and environment values and writes its two streams through the codec of its locale.
//! Each row of `contract_host_rows.json` holds the standard output, the standard error and the
//! exit status of `chaos/tools/validate_contract.py` at the commit the file names, under Python
//! 3.9.25, started as `python3 -I -B` from a copy named `chaos-validate-contract` in the tree
//! [`planted`] makes, with `LC_ALL` set to the row's locale. A row holds its arguments, its
//! environment values and its outputs as the hexadecimal digits of their bytes, and an output
//! above 1,500 bytes as its SHA-256 and its length.
//!
//! The rows stand under `en_US.iso88591` (ISO-8859-1), `ru_RU.koi8r` (KOI8-R) and `zh_CN.gb2312`
//! (GB2312); under `th_TH` (TIS-620), `zh_CN.gbk`, `zh_CN.gb18030`, `ja_JP.eucjp` and `yi_US`
//! (CP1255); and under four locales that keep UTF-8: `C`, `POSIX`, `en_US.utf8` and
//! `xx_YY.koi8r`, which exercises the UTF-8 fallback for an unavailable locale. The replay needs
//! the first eight and `en_US.utf8` installed on its host, with the C library's converters of
//! their codesets, and fails with the locale's name where one is absent.
//!
//! The file's three other lists capture the script's behavior under `C.UTF-8` in the tree
//! [`fixtures`] makes: `links`, a chain of links at each argument the script resolves;
//! `nonblocking`, standard output on a nonblocking pipe that is full or has one page of room;
//! and `terminal`, standard output on a terminal that hangs up after the start.

use std::ffi::{CString, OsString};
use std::fs::{self, File};
use std::io::{self, Read as _, Write as _};
use std::os::fd::{AsFd, AsRawFd as _, FromRawFd as _, OwnedFd};
use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _, symlink};
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::python::hexdigest;
use kestrike_tools::tools::chaos_validate_contract::NAME;

use crate::paths::tests::Scratch;
use crate::scratch_support::scratch_root;

use super::support::{COMMIT, PYTHON};

pub(super) const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const RECORDED: &str = include_str!("contract_host_rows.json");
const LEDGER: &str = include_str!("../chaos_contract_streams/ledger.json");
const PROJECT: &str = include_str!("../chaos_contract_streams/project.yaml");

/// `CODESETS` pairs each locale of a codeset other than UTF-8 with its recorded row count: the
/// first three hold every case, and the others the cases where the codec of their codeset
/// departs from the C library's tables (TIS-620, GBK, GB18030, EUC-JP) or where the C library
/// composes an argument (CP1255).
const CODESETS: [(&str, usize); 8] = [
    ("en_US.iso88591", 22),
    ("ru_RU.koi8r", 22),
    ("zh_CN.gb2312", 22),
    ("th_TH", 10),
    ("zh_CN.gbk", 10),
    ("zh_CN.gb18030", 10),
    ("ja_JP.eucjp", 10),
    ("yi_US", 10),
];
/// The locales that keep UTF-8, each with the count of its rows and whether the host installs it.
const UTF_8: [(&str, usize, bool); 4] = [
    ("C", 6, true),
    ("POSIX", 6, true),
    ("en_US.utf8", 6, true),
    ("xx_YY.koi8r", 6, false),
];

/// The replay treats a tool still running after 60 seconds as hung.
const LIMIT: Duration = Duration::from_secs(60);

/// The environment of each `git` command that makes the planted tree a repository. With the same
/// files it gives the commit the same id on every host.
const GIT: [(&str, &str); 10] = [
    ("PATH", "/usr/bin:/bin"),
    ("GIT_CONFIG_NOSYSTEM", "1"),
    ("GIT_ATTR_NOSYSTEM", "1"),
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_AUTHOR_NAME", "replay"),
    ("GIT_AUTHOR_EMAIL", "replay@example.invalid"),
    ("GIT_COMMITTER_NAME", "replay"),
    ("GIT_COMMITTER_EMAIL", "replay@example.invalid"),
    ("GIT_AUTHOR_DATE", "2026-11-20T00:00:00Z"),
    ("GIT_COMMITTER_DATE", "2026-11-20T00:00:00Z"),
];

pub(super) fn member<'a>(row: &'a Object, name: &str) -> &'a Value {
    row.get(name)
        .unwrap_or_else(|| panic!("a row holds {name}"))
}

pub(super) fn text(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("a recorded text is UTF-8"),
        other => panic!("{other:?} is no text"),
    }
}

fn count(value: &Value) -> usize {
    match value {
        Value::Integer(count) => count.to_string().parse().expect("a count"),
        other => panic!("{other:?} is no count"),
    }
}

pub(super) fn unhex(digits: &str) -> Vec<u8> {
    assert!(digits.len().is_multiple_of(2), "{digits}: whole bytes");
    (0..digits.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&digits[at..at + 2], 16).expect("two hexadecimal digits"))
        .collect()
}

/// The scratch directory of the replay. The checked helper makes it and gives its path up, so the
/// drop is its one removal.
pub(super) struct Tree(PathBuf);

impl Tree {
    /// `made` takes the path of a directory the checked helper makes under the scratch root.
    pub(super) fn made(label: &str) -> Self {
        Self(Scratch::within(scratch_root(), label).released())
    }

    pub(super) fn path(&self) -> &Path {
        &self.0
    }

    fn at(&self, name: &[u8]) -> PathBuf {
        self.path().join(OsString::from_vec(name.to_vec()))
    }

    pub(super) fn write(&self, name: &[u8], data: impl AsRef<[u8]>) {
        fs::write(self.at(name), data).expect("an input is written");
    }

    pub(super) fn directory(&self, name: &[u8]) {
        fs::create_dir(self.at(name)).expect("a directory is made");
    }

    fn git(&self, words: &[&str]) -> String {
        let output = crate::git_support::unmaintained(&mut Command::new(
            crate::git_support::git_under(&GIT),
        ))
        .args(words)
        .current_dir(self.path())
        .env_clear()
        .envs(GIT)
        .stdin(Stdio::null())
        .output()
        .expect("git starts");
        assert!(output.status.success(), "git {words:?}: {output:?}");
        String::from_utf8(output.stdout).expect("git prints UTF-8")
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let removed = fs::remove_dir_all(self.path());
        if !std::thread::panicking() {
            removed.expect("the scratch directory is removed");
        }
    }
}

/// `planted` makes the tree the rows were recorded in and gives it with the id of its commit.
/// The tree holds the ledger under three system names, plain, with U+00E9 and with U+0431. The
/// project files `project.yaml`, `one.yaml` and `two.yaml` list `chaos/`, `one/` and `two/`,
/// respectively. Receipt and run names include UTF-8 `r\xc3\xa9`, ISO-8859-1 `r\xe9`, and
/// two-byte sequences of GB2312. The repository's single commit includes `one/r\xe9.txt`, whose
/// name contains a byte invalid in UTF-8, and `two/\xd0\xb1.txt`, whose name contains U+0431
/// encoded in UTF-8.
pub(super) fn planted() -> (Tree, String) {
    let scratch = Tree::made("chaos-contract-host");
    let systems = [
        ("ledger.json", "kestrike-simulated"),
        ("accent.json", "kestrik\u{e9}-simulated"),
        ("cyrillic.json", "kestrike-\u{431}"),
        ("euro.json", "kestrike-\u{20ac}"),
        ("swap.json", "kestrike-\u{1e3f}"),
        ("control.json", "kestrike-\u{85}"),
    ];
    for (name, system) in systems {
        scratch.write(
            name.as_bytes(),
            LEDGER.replace("kestrike-simulated", system),
        );
    }
    scratch.write(b"project.yaml", PROJECT);
    scratch.directory(b"receipts");
    let listed: [&[u8]; 7] = [
        b"r\xe9",
        b"r\xc3\xa9",
        b"\xd6\xd0",
        b"\xce\xc4",
        b"q\x80",
        b"q\x85",
        b"\xa8\xbc",
    ];
    for name in listed {
        scratch.write(&[b"receipts/", name].concat(), "");
    }
    scratch.directory(b"receipts/\xd6\xd0run");
    scratch.write(b"receipts/\xd6\xd0run/x\xe9.txt", "");
    scratch.directory(b"runs");
    scratch.directory(b"runs/\xce\xc4");
    scratch.directory(b"runs/\xd6\xd0");
    scratch.write(b"m\xc3\xa0.json", "{}\n");
    scratch.write(b"\xe0\xc7.json", "{}\n");
    scratch.directory(b"ex\xe9");
    scratch.directory(b"ex\xe9/receipts");
    scratch.write(b"ex\xe9/ledger.json", LEDGER);
    scratch.write(b"ex\xe9/project.yaml", PROJECT);
    for stem in ["one", "two"] {
        let frozen = PROJECT.replace("  - chaos/", &format!("  - {stem}/"));
        assert_ne!(frozen, PROJECT, "the project file lists chaos/");
        scratch.write(format!("{stem}.yaml").as_bytes(), &frozen);
        scratch.directory(stem.as_bytes());
    }
    for name in [&b"one/a.txt"[..], b"one/r\xe9.txt", b"two/\xd0\xb1.txt"] {
        scratch.write(name, "frozen\n");
    }
    let listing = PROJECT.replace("  - chaos/", "  - three/fr@/").into_bytes();
    let listing: Vec<u8> = listing
        .iter()
        .map(|&byte| if byte == b'@' { 0xe9 } else { byte })
        .collect();
    assert!(listing.contains(&0xe9) && !PROJECT.contains('@'));
    scratch.write(b"three.yaml", &listing);
    scratch.directory(b"three");
    scratch.directory(b"three/fr\xe9");
    scratch.write(b"three/fr\xe9/a.txt", "frozen\n");
    scratch.git(&[
        "init",
        "-q",
        "-b",
        "main",
        "--object-format=sha1",
        "--template=",
    ]);
    let added = [
        "ledger.json",
        "one.yaml",
        "two.yaml",
        "three.yaml",
        "one",
        "two",
        "three",
    ];
    scratch.git(&[&["add", "--"][..], &added].concat());
    scratch.git(&["commit", "-q", "-m", "freeze"]);
    scratch.write(b"three.yaml", PROJECT.replace("  - chaos/", "  - one/"));
    let commit = scratch.git(&["rev-parse", "HEAD"]).trim().to_owned();
    (scratch, commit)
}

/// `installed` holds where the C library builds a locale object for `name`.
pub(super) fn installed(name: &str) -> bool {
    let name = CString::new(name).expect("a locale name holds no NUL");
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

/// `recorded` reads the recorded file, whose members and whose rows' ids are each named once, and
/// panics unless it names [`COMMIT`] and [`PYTHON`].
fn recorded() -> (Object, Vec<Object>) {
    let recorded = match json::parse_unique(RECORDED) {
        Ok(Value::Object(recorded)) => recorded,
        other => panic!("the recorded file is no object with each member named once: {other:?}"),
    };
    assert_eq!(text(member(&recorded, "commit")), COMMIT);
    assert_eq!(text(member(&recorded, "python")), PYTHON);
    let Value::Array(all) = member(&recorded, "rows") else {
        panic!("rows is no array");
    };
    let mut ids = std::collections::HashSet::new();
    let mut rows = Vec::new();
    for row in all {
        let Value::Object(row) = row else {
            panic!("{row:?} is no row");
        };
        let id = text(member(row, "id"));
        assert!(ids.insert(id), "the id {id} names two rows");
        rows.push(row.clone());
    }
    (recorded, rows)
}

/// `ran` sets `LC_ALL` from the row's `locale`, then applies the overrides of its `environment`.
/// It runs the tool in `scratch` and returns what the tool wrote on its two streams and its exit
/// status. Under the mode `closed-err` the tool starts without descriptor 2. If `ran` finds the
/// tool still running after [`LIMIT`], it attempts to kill and reap the tool, then panics.
fn ran(row: &Object, scratch: &Path) -> (Vec<u8>, Vec<u8>, Option<i32>) {
    let label = text(member(row, "id"));
    let Value::Array(args) = member(row, "args") else {
        panic!("{label}: args is no array");
    };
    let Value::Object(extra) = member(row, "environment") else {
        panic!("{label}: environment is no object");
    };
    let bytes = |value: &Value| OsString::from_vec(unhex(text(value)));
    let mut command = Command::new(BINARY);
    command
        .arg(scratch)
        .arg(NAME)
        .args(args.iter().map(bytes))
        .current_dir(scratch)
        .env_clear()
        .env("LC_ALL", text(member(row, "locale")))
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // Preserving `LOCPATH` and `GCONV_PATH` lets the tool use the host's locale and converter
    // search paths.
    for name in ["LOCPATH", "GCONV_PATH"] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    for (name, value) in extra.iter() {
        command.env(name.to_str().expect("a variable's name"), bytes(value));
    }
    match text(member(row, "mode")) {
        "plain" => {}
        "closed-err" => {
            // SAFETY: between fork and `execve`, the closure calls the async-signal-safe `close`
            // on descriptor 2 and, on failure, returns `io::Error::last_os_error()`.
            unsafe {
                command.pre_exec(|| match libc::close(2) {
                    0 => Ok(()),
                    _ => Err(io::Error::last_os_error()),
                });
            }
        }
        other => panic!("{label}: {other} is no mode"),
    }
    let child = command
        .spawn()
        .unwrap_or_else(|error| panic!("{label}: the tool starts: {error}"));
    finished(child, label)
}

/// `finished` polls `child` for exit, then reads each output pipe it holds to its end, standard
/// output before standard error. If `try_wait` fails or reports a running child at or after
/// [`LIMIT`], `finished` attempts to kill and reap `child`, then panics.
pub(super) fn finished(mut child: Child, label: &str) -> (Vec<u8>, Vec<u8>, Option<i32>) {
    let begun = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if begun.elapsed() < LIMIT => std::thread::sleep(Duration::from_millis(5)),
            other => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("{label}: the tool has not ended within {LIMIT:?}: {other:?}");
            }
        }
    };
    let mut out = Vec::new();
    let mut err = Vec::new();
    if let Some(mut pipe) = child.stdout.take() {
        pipe.read_to_end(&mut out).expect("standard output is read");
    }
    if let Some(mut pipe) = child.stderr.take() {
        pipe.read_to_end(&mut err).expect("standard error is read");
    }
    (out, err, status.code())
}

/// The row records the expected output under `stream` as the hexadecimal digits of its bytes, or
/// as the SHA-256 and the length of a longer output.
fn same(row: &Object, stream: &str, written: &[u8]) -> bool {
    match member(row, stream) {
        Value::Object(digest) => {
            text(member(digest, "sha256")) == hexdigest(written)
                && count(member(digest, "length")) == written.len()
        }
        whole => unhex(text(whole)) == written,
    }
}

/// `listed` gives the rows the recorded file holds under `key`, each id named once.
fn listed(recorded: &Object, key: &str) -> Vec<Object> {
    let Value::Array(all) = member(recorded, key) else {
        panic!("{key} is no array");
    };
    let mut ids = std::collections::HashSet::new();
    let rows: Vec<Object> = all
        .iter()
        .map(|row| match row {
            Value::Object(row) => row.clone(),
            other => panic!("{key}: {other:?} is no row"),
        })
        .collect();
    for row in &rows {
        let id = text(member(row, "id"));
        assert!(
            ids.insert(id.to_owned()),
            "{key}: the id {id} names two rows"
        );
    }
    rows
}

fn words(row: &Object) -> Vec<&str> {
    match member(row, "args") {
        Value::Array(args) => args.iter().map(text).collect(),
        other => panic!("{other:?} is no list of arguments"),
    }
}

/// `wide` gives the ledger of a row's `wide` member: one top-level member for each length, named
/// `k` followed by the zero-based index padded to at least three digits and `length - 4` copies
/// of `x`.
fn wide(lengths: &Value) -> String {
    let Value::Array(lengths) = lengths else {
        panic!("{lengths:?} is no list of lengths");
    };
    let members: Vec<String> = lengths
        .iter()
        .enumerate()
        .map(|(at, length)| format!("\"k{at:03}{}\": 1", "x".repeat(count(length) - 4)))
        .collect();
    format!("{{{}}}", members.join(", "))
}

/// `fixtures` makes the tree of the link, pipe and terminal rows: the ledger and the project file
/// at the top and under `real/`, with `real/policy.md` and `real/receipts/`, and `empty.json`.
fn fixtures() -> Tree {
    let scratch = Tree::made("chaos-contract-host");
    scratch.directory(b"real");
    scratch.directory(b"real/receipts");
    for folder in [&b""[..], b"real/"] {
        scratch.write(&[folder, b"ledger.json"].concat(), LEDGER);
        scratch.write(&[folder, b"project.yaml"].concat(), PROJECT);
    }
    scratch.write(b"real/policy.md", "policy\n");
    scratch.write(b"empty.json", "{}\n");
    scratch
}

/// `tool` configures the command to run in `scratch` with `args` and `LC_ALL=C.UTF-8`, with the
/// null device as standard input and a pipe as standard error.
fn tool(scratch: &Tree, args: &[&str]) -> Command {
    let mut command = Command::new(BINARY);
    command
        .arg(scratch.path())
        .arg(NAME)
        .args(args)
        .current_dir(scratch.path())
        .env_clear()
        .envs([("LC_ALL", "C.UTF-8"), ("PATH", "/usr/bin:/bin")])
        .stdin(Stdio::null())
        .stderr(Stdio::piped());
    command
}

/// `differences` names each of `streams`, pairs of a row's member and the bytes the run gave
/// for it, and the exit that differ from what `row` holds.
pub(super) fn differences(
    row: &Object,
    streams: &[(&str, &[u8])],
    code: Option<i32>,
) -> Vec<String> {
    let mut differences: Vec<String> = streams
        .iter()
        .filter(|(stream, written)| !same(row, stream, written))
        .map(|(stream, written)| format!("{stream}: {:?}", written.escape_ascii().to_string()))
        .collect();
    if i32::try_from(count(member(row, "exit"))).ok() != code {
        differences.push(format!("the exit: {code:?}"));
    }
    differences
}

#[test]
fn the_rows_stand_under_the_listed_codesets_and_the_locales_that_keep_utf_8() {
    let (_, rows) = recorded();
    let of = |locale: &str| {
        rows.iter()
            .filter(|row| text(member(row, "locale")) == locale)
            .count()
    };
    for (locale, count) in CODESETS {
        assert_eq!(of(locale), count, "the rows of {locale}");
        assert!(installed(locale), "the host installs no locale {locale}");
    }
    for (locale, count, present) in UTF_8 {
        assert_eq!(of(locale), count, "the rows of {locale}");
        assert_eq!(installed(locale), present, "the locale {locale}");
    }
    let total: usize = CODESETS.iter().map(|(_, count)| count).sum::<usize>()
        + UTF_8.iter().map(|(_, count, _)| count).sum::<usize>();
    assert_eq!(rows.len(), total, "every row stands under a listed locale");
}

#[test]
fn the_tool_reads_and_writes_by_the_codec_of_its_locale_as_the_script_does() {
    let (recorded, rows) = recorded();
    let (scratch, commit) = planted();
    assert_eq!(
        text(member(&recorded, "freeze")),
        commit,
        "the planted tree's commit is the one the rows name"
    );
    let mut differing = Vec::new();
    for row in &rows {
        let (out, err, code) = ran(row, scratch.path());
        let streams: [(&str, &[u8]); 2] = [("stdout", &out), ("stderr", &err)];
        noted(&mut differing, row, differences(row, &streams, code));
    }
    settled(&differing, rows.len());
}

pub(super) fn noted(differing: &mut Vec<String>, row: &Object, differences: Vec<String>) {
    if !differences.is_empty() {
        let id = text(member(row, "id"));
        differing.push(format!("{id}: {}", differences.join("; ")));
    }
}

pub(super) fn settled(differing: &[String], rows: usize) {
    assert!(
        differing.is_empty(),
        "{} of {rows} rows differ:\n{}",
        differing.len(),
        differing.join("\n")
    );
}

/// Each row of `links` holds a chain of `count` links, each the target of the one before and
/// the last link pointing to `end`, at the argument its site names; under `relative-policy` the
/// link `real/approval-policy.md` leads to the chain's first link.
#[test]
fn a_chain_of_links_ends_where_the_script_s_recursion_ends() {
    let (recorded, _) = recorded();
    let rows = listed(&recorded, "links");
    assert_eq!(rows.len(), 11);
    let mut differing = Vec::new();
    for row in &rows {
        let scratch = fixtures();
        scratch.directory(b"chain");
        let links = count(member(row, "count"));
        for at in 0..links {
            let target = match at + 1 {
                next if next < links => format!("l{next}"),
                _ => text(member(row, "end")).to_owned(),
            };
            symlink(target, scratch.at(format!("chain/l{at}").as_bytes())).expect("a link");
        }
        if text(member(row, "site")) == "relative-policy" {
            symlink("../chain/l0", scratch.at(b"real/approval-policy.md")).expect("a link");
        }
        let mut command = tool(&scratch, &words(row));
        command.stdout(Stdio::piped());
        let child = command.spawn().expect("the tool starts");
        let (out, err, code) = finished(child, text(member(row, "id")));
        let streams: [(&str, &[u8]); 2] = [("stdout", &out), ("stderr", &err)];
        noted(&mut differing, row, differences(row, &streams, code));
    }
    settled(&differing, rows.len());
}

fn block_of(descriptor: impl AsFd) -> usize {
    let copy = descriptor
        .as_fd()
        .try_clone_to_owned()
        .expect("the descriptor is duplicated");
    let status = File::from(copy)
        .metadata()
        .expect("the descriptor has a status");
    usize::try_from(status.blksize()).expect("a block size")
}

/// Each row of `nonblocking` holds the bytes a nonblocking pipe took behind its fill, `taken`,
/// where the pipe had `room` bytes free at the start and its reader stayed open and unread until
/// the exit. The rows hold for the pipe capacity and the block size the file names.
#[test]
fn a_nonblocking_standard_output_that_would_block_keeps_a_block_and_ends_120() {
    let (recorded, _) = recorded();
    let rows = listed(&recorded, "nonblocking");
    assert_eq!(rows.len(), 20);
    assert_eq!(count(member(&recorded, "pipe")), 65536);
    let scratch = fixtures();
    let mut differing = Vec::new();
    for row in &rows {
        let label = text(member(row, "id"));
        if let lengths @ Value::Array(_) = member(row, "wide") {
            scratch.write(b"wide.json", wide(lengths));
        }
        let (mut reader, mut writer) = io::pipe().expect("the pipe is made");
        let raw = writer.as_raw_fd();
        // SAFETY: each `fcntl` call takes the open descriptor and integers and reads no memory
        // of the caller.
        let (size, set) = unsafe {
            let flags = libc::fcntl(raw, libc::F_GETFL);
            let set = flags >= 0 && libc::fcntl(raw, libc::F_SETFL, flags | libc::O_NONBLOCK) == 0;
            (libc::fcntl(raw, libc::F_GETPIPE_SZ), set)
        };
        assert!(set, "{label}: the pipe takes O_NONBLOCK");
        let capacity = usize::try_from(size).expect("the pipe names its capacity");
        assert!(
            capacity.is_multiple_of(4096) && capacity >= 8192,
            "{label}: a pipe of {capacity} bytes"
        );
        let block = count(member(&recorded, "pipe_block"));
        assert_eq!(
            block_of(&writer),
            block,
            "{label}: the block size of a pipe"
        );
        let fill = capacity - count(member(row, "room"));
        let mut filled = 0;
        while filled < fill {
            filled += writer.write(&[b'.'; 4096]).expect("the pipe takes a page");
        }
        assert_eq!(filled, fill, "{label}: the fill");
        let child = {
            let mut command = tool(&scratch, &words(row));
            command.stdout(writer);
            command.spawn().expect("the tool starts")
        };
        let (_, err, code) = finished(child, label);
        let mut data = Vec::new();
        reader.read_to_end(&mut data).expect("the pipe is read");
        let streams: [(&str, &[u8]); 2] = [("taken", &data[fill..]), ("stderr", &err)];
        noted(&mut differing, row, differences(row, &streams, code));
    }
    settled(&differing, rows.len());
}

/// `terminal` returns the pseudoterminal's master and slave descriptors. It opens both with
/// `O_CLOEXEC`, so a program another case starts meanwhile holds neither after its `exec`, and
/// the terminal hangs up when the last descriptor for the master closes.
fn terminal() -> (OwnedFd, OwnedFd) {
    let flags = libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC;
    let failed = |what: &str| -> ! { panic!("{what}: {}", io::Error::last_os_error()) };
    // SAFETY: `posix_openpt` takes its flags by value and returns a new descriptor or -1.
    let master = unsafe { libc::posix_openpt(flags) };
    if master < 0 {
        failed("a terminal opens");
    }
    // SAFETY: `posix_openpt` returned a new open descriptor that this call alone owns.
    let master = unsafe { OwnedFd::from_raw_fd(master) };
    // SAFETY: `grantpt` and `unlockpt` take the open descriptor by value. `TIOCGPTPEER` takes
    // the open descriptor and open flags by value and returns a new descriptor or -1.
    let slave = unsafe {
        if libc::grantpt(master.as_raw_fd()) != 0 || libc::unlockpt(master.as_raw_fd()) != 0 {
            failed("the terminal is unlocked");
        }
        libc::ioctl(master.as_raw_fd(), libc::TIOCGPTPEER, flags)
    };
    if slave < 0 {
        failed("the terminal's other end opens");
    }
    // SAFETY: the ioctl returned a new open descriptor that this call alone owns.
    (master, unsafe { OwnedFd::from_raw_fd(slave) })
}

/// `held` opens the FIFO at `path` for writing once `child` has opened it for reading. It
/// attempts to kill and reap `child` and panics where `child` has ended, the open fails for
/// another reason than a missing reader, or elapsed time reaches [`LIMIT`] after a failed open.
fn held(path: &Path, child: &mut Child, label: &str) -> File {
    let begun = Instant::now();
    loop {
        let opened = fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path);
        let ended = match opened {
            Ok(writer) => return writer,
            Err(error) if error.raw_os_error() == Some(libc::ENXIO) => child.try_wait(),
            Err(error) => Err(error),
        };
        if !matches!(ended, Ok(None)) || begun.elapsed() >= LIMIT {
            let _ = child.kill();
            let _ = child.wait();
            panic!("{label}: the tool has not opened its ledger within {LIMIT:?}: {ended:?}");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// `fed` writes `bytes` to `writer`, a nonblocking descriptor of the FIFO `child` reads, and
/// waits 5 ms where the FIFO is full. It attempts to kill and reap `child` and panics where a
/// write returns an error other than `WouldBlock` or `Interrupted`, or the elapsed time after a
/// write error reaches [`LIMIT`].
fn fed(writer: &mut File, bytes: &[u8], child: &mut Child, label: &str) {
    let begun = Instant::now();
    let mut rest = bytes;
    while !rest.is_empty() {
        let failed = match writer.write(rest) {
            Ok(wrote) => {
                rest = &rest[wrote.min(rest.len())..];
                continue;
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => None,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => None,
            Err(error) => Some(error),
        };
        if failed.is_some() || begun.elapsed() >= LIMIT {
            let _ = child.kill();
            let _ = child.wait();
            panic!("{label}: the FIFO has not taken the ledger within {LIMIT:?}: {failed:?}");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// `hung_up` returns once a poll of `slave`, a descriptor of the terminal's slave end, reports
/// the hang-up that follows the close of the last descriptor for its master. A child that
/// another case starts holds a copy of the master until its `exec`, so the close of this
/// process's descriptor alone can leave the terminal open.
///
/// # Panics
///
/// `hung_up` panics if no poll reports the hang-up within [`LIMIT`], or `poll` fails with an
/// error other than `EINTR`.
fn hung_up(slave: &OwnedFd, label: &str) {
    let begun = Instant::now();
    loop {
        let mut polled = libc::pollfd {
            fd: slave.as_raw_fd(),
            events: 0,
            revents: 0,
        };
        // SAFETY: `poll` reads and writes the one `pollfd` behind the pointer, which lives
        // through the call.
        let ready = unsafe { libc::poll(&raw mut polled, 1, 5) };
        if ready < 0 {
            let error = io::Error::last_os_error();
            assert_eq!(error.kind(), io::ErrorKind::Interrupted, "{label}: {error}");
        } else if polled.revents & libc::POLLHUP != 0 {
            return;
        }
        assert!(
            begun.elapsed() < LIMIT,
            "{label}: the terminal has not hung up within {LIMIT:?}"
        );
    }
}

/// Each row of `terminal` holds the standard error and the exit of a run whose standard output
/// is a terminal that hangs up after the start: the ledger is a FIFO, the terminal's master
/// closes once the tool has opened that FIFO, and the ledger's text follows. The rows hold for
/// the block size recorded in `terminal_block`.
#[test]
fn a_terminal_that_hangs_up_behind_the_start_refuses_at_the_write() {
    let (recorded, _) = recorded();
    let rows = listed(&recorded, "terminal");
    assert_eq!(rows.len(), 5);
    let scratch = fixtures();
    let fifo = scratch.at(b"held.json");
    let name = CString::new(fifo.as_os_str().as_bytes()).expect("a path holds no NUL");
    let mut differing = Vec::new();
    for row in &rows {
        let label = text(member(row, "id"));
        let ledger = match text(member(row, "ledger")) {
            "empty" => "{}\n".to_owned(),
            "clean" => LEDGER.to_owned(),
            "wide" => wide(member(row, "wide")),
            other => panic!("{label}: {other} is no ledger"),
        };
        // SAFETY: `mkfifo` reads the NUL-terminated `name`, which lives through the call.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0, "{label}");
        let (master, slave) = terminal();
        let block = count(member(&recorded, "terminal_block"));
        assert_eq!(
            block_of(&slave),
            block,
            "{label}: the block size of a terminal"
        );
        let watched = slave.try_clone().expect("the slave is duplicated");
        let mut child = {
            let mut command = tool(&scratch, &words(row));
            command.stdout(slave);
            command.spawn().expect("the tool starts")
        };
        let mut writer = held(&fifo, &mut child, label);
        drop(master);
        hung_up(&watched, label);
        drop(watched);
        fed(&mut writer, ledger.as_bytes(), &mut child, label);
        drop(writer);
        let (_, err, code) = finished(child, label);
        fs::remove_file(&fifo).expect("the FIFO is removed");
        let streams: [(&str, &[u8]); 1] = [("stderr", &err)];
        noted(&mut differing, row, differences(row, &streams, code));
    }
    settled(&differing, rows.len());
}
