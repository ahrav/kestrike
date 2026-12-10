//! The replay compares what the built chaos tools write under the codec of a locale with what
//! the scripts wrote, on the tree `contract_host::planted` makes with the files [`added`] writes
//! into that tree. Each row of `locale_host_rows.json` holds the standard output, the
//! standard error and the exit status of the row's script at the commit the file names, under
//! Python 3.9.25, started as `python3 -I -B` from a copy under the tool's name, with `LC_ALL` set
//! to the row's locale. A row holds its arguments, its environment values and its outputs as the
//! hexadecimal digits of their bytes, and an output above 1,500 bytes as its SHA-256 and its
//! length.
//!
//! The rows stand under `zh_TW.big5` (BIG5), `zh_HK.big5hkscs` (BIG5-HKSCS) and `ko_KR.euckr`
//! (EUC-KR), whose codecs in Python differ from the C library's tables; under `hy_AM.armscii8`,
//! `zh_TW.euctw` and `ka_GE.georgianps`, whose codesets Python holds no codec for, so the
//! interpreter ends at its start; and under the locales of the argument rows. The replay needs
//! each of [`LOCALES`] installed on its host and fails with the locale's name where one is absent.
//!
//! Under the mode `startup` a row holds the interpreter's fatal error, whose line
//! `Current thread 0x…` names a thread by sixteen hexadecimal digits that change from run to run.
//! The row holds them as zeros, and the replay reads the tool's sixteen digits as zeros too.

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt as _;
use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::{Command, Stdio};

use kestrike_tools::json::{self, Object, Value};

use super::contract_host::{
    BINARY, Scratch, differences, finished, installed, member, noted, planted, settled, text, unhex,
};
use super::support::{COMMIT, PYTHON, top};

const RECORDED: &str = include_str!("locale_host_rows.json");
const LEDGER: &str = include_str!("../chaos_contract_streams/ledger.json");
const PROJECT: &str = include_str!("../chaos_contract_streams/project.yaml");

/// Each locale of the rows with its recorded row count.
const LOCALES: [(&str, usize); 12] = [
    ("zh_TW.big5", 46),
    ("zh_HK.big5hkscs", 46),
    ("ko_KR.euckr", 48),
    ("zh_CN.gb2312", 5),
    ("zh_CN.gbk", 4),
    ("C", 6),
    ("hy_AM.armscii8", 4),
    ("zh_TW.euctw", 4),
    ("ka_GE.georgianps", 4),
    ("en_US.iso88591", 3),
    ("ru_RU.koi8r", 2),
    ("en_US.utf8", 2),
];

/// The names under `names/`: the sequences where Python's codecs of BIG5, BIG5-HKSCS and EUC-KR
/// differ from the C library's tables, and `B0 A1`, which decodes under each of the three.
const NAMES: [&[u8]; 16] = [
    b"\xc7\xc9",
    b"q\x80",
    b"q\x9f",
    b"\x88\x62",
    b"\xa4\xd4\xa4\xa1\xa4\xbf\xa4\xa2",
    b"\xa4\xd4\xa4\xa1\xa4\xbf",
    b"\xa2\xe8",
    b"\xa4\xd4x",
    b"\xa3\xe1",
    b"\xa1\x45",
    b"\x87\x7a",
    b"\xa1\xfe",
    b"\xa2\x41",
    b"\xf9\xd6",
    b"\xc8\x40",
    b"\xb0\xa1",
];

/// `added` writes the files of this module's rows into the planted tree: the ledger under six
/// system names, `names/` with an empty file for each of [`NAMES`], and the project file under
/// the GB2312 bytes of `m\u{e0}.json`. The planted `m\xc3\xa0.json` holds `{}`.
fn added(scratch: &Scratch) {
    let systems = [
        ("pair.json", "kestrike-\u{ca}\u{304}"),
        ("hangul.json", "kestrike-\u{ac02}"),
        ("won.json", "kestrike-\u{20a9}"),
        ("slash.json", "kestrike-\u{ff0f}"),
        ("hkscs.json", "kestrike-\u{3875}"),
        ("kana.json", "kestrike-\u{3041}"),
    ];
    for (name, system) in systems {
        scratch.write(
            name.as_bytes(),
            LEDGER.replace("kestrike-simulated", system),
        );
    }
    scratch.directory(b"names");
    for name in NAMES {
        scratch.write(&[b"names/", name].concat(), "");
    }
    scratch.write(b"m\xa8\xa4.json", PROJECT);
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

/// `zeroed` writes zeros over the sixteen hexadecimal digits behind each `Current thread 0x` of
/// `written` and returns the number of such runs of digits, those already zeros included.
fn zeroed(written: &mut [u8]) -> usize {
    const HEAD: &[u8] = b"Current thread 0x";
    let starts: Vec<usize> = written
        .windows(HEAD.len())
        .enumerate()
        .filter(|(_, window)| *window == HEAD)
        .map(|(at, _)| at + HEAD.len())
        .collect();
    let mut found = 0;
    for start in starts {
        if let Some(digits) = written.get_mut(start..start + 16)
            && digits.iter().all(u8::is_ascii_hexdigit)
        {
            digits.fill(b'0');
            found += 1;
        }
    }
    found
}

/// `ran` starts the row's tool in `scratch` with `LC_ALL` set from the row's `locale`, then the
/// overrides of its `environment`, and returns
/// what the tool wrote on its two streams and its exit status. The tool's top is `scratch`, or
/// this checkout for a row whose `top` says `checkout`. The recorded `checkout` rows exit with
/// code 2 before the harness writes to the checkout, and `ran` panics where such a run left an
/// entry of its run id under `chaos/runs` or `chaos/receipts`. Under the mode `closed-err` the
/// tool starts without descriptor 2, and under the mode `startup` `ran` reads the thread's digits
/// of standard error as zeros.
fn ran(row: &Object, scratch: &Path) -> (Vec<u8>, Vec<u8>, Option<i32>) {
    let label = text(member(row, "id"));
    let Value::Array(args) = member(row, "args") else {
        panic!("{label}: args is no array");
    };
    let bytes = |value: &Value| OsString::from_vec(unhex(text(value)));
    let within = row.get("top").map(text);
    let top = match within {
        None => scratch.to_owned(),
        Some("checkout") => top(),
        Some(other) => panic!("{label}: {other} is no top"),
    };
    let mut command = Command::new(BINARY);
    command
        .arg(&top)
        .arg(text(member(row, "tool")))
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
    let Value::Object(extra) = member(row, "environment") else {
        panic!("{label}: environment is no object");
    };
    for (name, value) in extra.iter() {
        command.env(name.to_str().expect("a variable's name"), bytes(value));
    }
    let mode = text(member(row, "mode"));
    match mode {
        "plain" | "startup" => {}
        "closed-err" => {
            // SAFETY: between fork and `execve`, the closure calls the async-signal-safe `close`
            // on descriptor 2 and, on failure, returns `io::Error::last_os_error()`.
            unsafe {
                command.pre_exec(|| match libc::close(2) {
                    0 => Ok(()),
                    _ => Err(std::io::Error::last_os_error()),
                });
            }
        }
        other => panic!("{label}: {other} is no mode"),
    }
    let child = command
        .spawn()
        .unwrap_or_else(|error| panic!("{label}: the tool starts: {error}"));
    let (out, mut err, code) = finished(child, label);
    if within.is_some() {
        let run = args.get(1).map(bytes).expect("a run id");
        let run = run.to_str().expect("a run id is ASCII");
        for entry in [
            format!("chaos/runs/{run}"),
            format!("chaos/receipts/{run}"),
            format!("chaos/receipts/.{run}.staging"),
        ] {
            let left = std::fs::symlink_metadata(top.join(&entry));
            assert!(left.is_err(), "{label}: the run left {entry}");
        }
    }
    if mode == "startup" {
        let _ = zeroed(&mut err);
    }
    (out, err, code)
}

#[test]
fn the_rows_stand_under_the_listed_locales() {
    let (_, rows) = recorded();
    for (locale, count) in LOCALES {
        let of = rows
            .iter()
            .filter(|row| text(member(row, "locale")) == locale)
            .count();
        assert_eq!(of, count, "the rows of {locale}");
        assert!(installed(locale), "the host installs no locale {locale}");
    }
    let total: usize = LOCALES.iter().map(|(_, count)| count).sum();
    assert_eq!(rows.len(), total, "every row stands under a listed locale");
}

#[test]
fn the_thread_s_digits_read_as_zeros() {
    let mut line = b"x\nCurrent thread 0x0000ffffa8f33420 (most recent call first):\n".to_vec();
    assert_eq!(zeroed(&mut line), 1);
    assert_eq!(
        line,
        b"x\nCurrent thread 0x0000000000000000 (most recent call first):\n"
    );
    let mut short = b"Current thread 0x12 (most".to_vec();
    assert_eq!(zeroed(&mut short), 0);
    assert_eq!(short, b"Current thread 0x12 (most");
}

#[test]
fn the_tools_read_and_write_by_python_s_codec_of_the_locale_as_the_scripts_do() {
    let (recorded, rows) = recorded();
    let (scratch, commit) = planted();
    assert_eq!(
        text(member(&recorded, "freeze")),
        commit,
        "the planted tree's commit is the one the rows name"
    );
    added(&scratch);
    let mut differing = Vec::new();
    for row in &rows {
        let (out, err, code) = ran(row, &scratch.0);
        let streams: [(&str, &[u8]); 2] = [("stdout", &out), ("stderr", &err)];
        noted(&mut differing, row, differences(row, &streams, code));
    }
    settled(&differing, rows.len());
}
