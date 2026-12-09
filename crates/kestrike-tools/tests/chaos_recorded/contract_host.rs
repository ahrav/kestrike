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
//! (GB2312), and under four locales that keep UTF-8: `C`, `POSIX`, `en_US.utf8` and `xx_YY.koi8r`,
//! which exercises the UTF-8 fallback for an unavailable locale. The replay needs the first three
//! and `en_US.utf8` installed on its host, with the C library's converters of KOI8-R and GB2312,
//! and fails with the locale's name where one is absent.

use std::ffi::{CString, OsString};
use std::fs;
use std::io::{self, Read as _};
use std::os::unix::ffi::OsStringExt as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::python::hexdigest;
use kestrike_tools::tools::chaos_validate_contract::NAME;

use crate::pre_push_checks::push::fresh;
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const RECORDED: &str = include_str!("contract_host_rows.json");
const LEDGER: &str = include_str!("../chaos_contract_streams/ledger.json");
const PROJECT: &str = include_str!("../chaos_contract_streams/project.yaml");

/// `COMMIT` identifies the frozen script revision used to record the rows.
const COMMIT: &str = "7592e8ab22ec6810fe3fce64e2ad1d23224842c1";
const PYTHON: &str = "3.9.25";

/// `CODESETS` pairs each ISO-8859-1, KOI8-R and GB2312 locale with its recorded row count.
const CODESETS: [(&str, usize); 3] = [
    ("en_US.iso88591", 14),
    ("ru_RU.koi8r", 14),
    ("zh_CN.gb2312", 14),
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
const GIT: [(&str, &str); 9] = [
    ("PATH", "/usr/bin:/bin"),
    ("GIT_CONFIG_NOSYSTEM", "1"),
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_AUTHOR_NAME", "replay"),
    ("GIT_AUTHOR_EMAIL", "replay@example.invalid"),
    ("GIT_COMMITTER_NAME", "replay"),
    ("GIT_COMMITTER_EMAIL", "replay@example.invalid"),
    ("GIT_AUTHOR_DATE", "2026-11-20T00:00:00Z"),
    ("GIT_COMMITTER_DATE", "2026-11-20T00:00:00Z"),
];

fn member<'a>(row: &'a Object, name: &str) -> &'a Value {
    row.get(name)
        .unwrap_or_else(|| panic!("a row holds {name}"))
}

fn text(value: &Value) -> &str {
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

fn unhex(digits: &str) -> Vec<u8> {
    assert!(digits.len().is_multiple_of(2), "{digits}: whole bytes");
    (0..digits.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&digits[at..at + 2], 16).expect("two hexadecimal digits"))
        .collect()
}

/// The scratch directory of the replay. The drop removes it.
struct Scratch(PathBuf);

impl Scratch {
    fn at(&self, name: &[u8]) -> PathBuf {
        self.0.join(OsString::from_vec(name.to_vec()))
    }

    fn write(&self, name: &[u8], data: &str) {
        fs::write(self.at(name), data).expect("an input is written");
    }

    fn directory(&self, name: &[u8]) {
        fs::create_dir(self.at(name)).expect("a directory is made");
    }

    fn git(&self, words: &[&str]) -> String {
        let output = Command::new("git")
            .args(words)
            .current_dir(&self.0)
            .env_clear()
            .envs(GIT)
            .stdin(Stdio::null())
            .output()
            .expect("git starts");
        assert!(output.status.success(), "git {words:?}: {output:?}");
        String::from_utf8(output.stdout).expect("git prints UTF-8")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let removed = fs::remove_dir_all(&self.0);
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
fn planted() -> (Scratch, String) {
    let scratch = Scratch(fresh(scratch_root(), "chaos-contract-host-"));
    let systems = [
        ("ledger.json", "kestrike-simulated"),
        ("accent.json", "kestrik\u{e9}-simulated"),
        ("cyrillic.json", "kestrike-\u{431}"),
    ];
    for (name, system) in systems {
        scratch.write(
            name.as_bytes(),
            &LEDGER.replace("kestrike-simulated", system),
        );
    }
    scratch.write(b"project.yaml", PROJECT);
    scratch.directory(b"receipts");
    for name in [&b"r\xe9"[..], b"r\xc3\xa9", b"\xd6\xd0", b"\xce\xc4"] {
        scratch.write(&[b"receipts/", name].concat(), "");
    }
    scratch.directory(b"receipts/\xd6\xd0run");
    scratch.write(b"receipts/\xd6\xd0run/x\xe9.txt", "");
    scratch.directory(b"runs");
    scratch.directory(b"runs/\xce\xc4");
    scratch.directory(b"runs/\xd6\xd0");
    for stem in ["one", "two"] {
        let frozen = PROJECT.replace("  - chaos/", &format!("  - {stem}/"));
        assert_ne!(frozen, PROJECT, "the project file lists chaos/");
        scratch.write(format!("{stem}.yaml").as_bytes(), &frozen);
        scratch.directory(stem.as_bytes());
    }
    for name in [&b"one/a.txt"[..], b"one/r\xe9.txt", b"two/\xd0\xb1.txt"] {
        scratch.write(name, "frozen\n");
    }
    scratch.git(&["init", "-q", "-b", "main", "--object-format=sha1"]);
    let added = ["ledger.json", "one.yaml", "two.yaml", "one", "two"];
    scratch.git(&[&["add", "--"][..], &added].concat());
    scratch.git(&["commit", "-q", "-m", "freeze"]);
    let commit = scratch.git(&["rev-parse", "HEAD"]).trim().to_owned();
    (scratch, commit)
}

/// `installed` holds where the C library builds a locale object for `name`.
fn installed(name: &str) -> bool {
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
    let mut child = command
        .spawn()
        .unwrap_or_else(|error| panic!("{label}: the tool starts: {error}"));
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

#[test]
fn the_rows_stand_under_three_codesets_and_the_locales_that_keep_utf_8() {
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
        let (out, err, code) = ran(row, &scratch.0);
        let mut differences = Vec::new();
        if !same(row, "stdout", &out) {
            differences.push(format!(
                "standard output: {:?}",
                out.escape_ascii().to_string()
            ));
        }
        if !same(row, "stderr", &err) {
            differences.push(format!(
                "standard error: {:?}",
                err.escape_ascii().to_string()
            ));
        }
        if i32::try_from(count(member(row, "exit"))).ok() != code {
            differences.push(format!("the exit: {code:?}"));
        }
        if !differences.is_empty() {
            differing.push(format!(
                "{}: {}",
                text(member(row, "id")),
                differences.join("; ")
            ));
        }
    }
    assert!(
        differing.is_empty(),
        "{} of {} rows differ:\n{}",
        differing.len(),
        rows.len(),
        differing.join("\n")
    );
}
