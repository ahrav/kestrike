use std::ffi::CString;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::{BOUND, Record, Refusal};
use crate::paths::tests::Scratch;

const SOURCES: &str = "crates/kestrike/src";
const DIGITS: &str = "0123456789abcdef";

/// The time each case gives its record; a source at `built(0)` is as old as the record.
fn built(later: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + later)
}

fn written(path: &Path, text: &[u8], time: SystemTime) {
    fs::create_dir_all(path.parent().expect("a file has a parent")).expect("made");
    fs::write(path, text).expect("the file is written");
    let file = fs::File::options().write(true).open(path).expect("opens");
    file.set_modified(time).expect("the time is set");
}

/// Callers must keep the returned `Scratch` alive while using `top`; dropping it removes the
/// checkout.
fn checkout(label: &str, sources: &[&str]) -> (Scratch, PathBuf) {
    let scratch = Scratch::new(label);
    let top = scratch.0.join("top");
    for source in sources {
        written(&top.join(SOURCES).join(source), b"", built(0));
    }
    (scratch, top)
}

/// The text rustc writes for a unit whose outputs are `targets` and whose build read `listed`, each
/// `listed` path copied verbatim.
fn text_for(targets: &[&str], listed: &[&str]) -> String {
    let paths = listed.join(" ");
    let mut text = String::new();
    for target in targets {
        text.push_str(&format!("/built/debug/deps/{target}: {paths}\n\n"));
    }
    for path in listed {
        text.push_str(&format!("{path}:\n"));
    }
    text.push_str("\n# env-dep:CARGO_PKG_NAME=kestrike\n");
    text
}

fn library() -> [String; 3] {
    [
        format!("kestrike-{DIGITS}.d"),
        format!("libkestrike-{DIGITS}.rlib"),
        format!("libkestrike-{DIGITS}.rmeta"),
    ]
}

fn record(top: &Path, listed: &[&str]) -> PathBuf {
    let targets = library();
    let targets: Vec<&str> = targets.iter().map(String::as_str).collect();
    let path = top.with_file_name(format!("kestrike-{DIGITS}.d"));
    written(&path, text_for(&targets, listed).as_bytes(), built(0));
    path
}

fn unreadable(top: &Path, path: &Path) -> String {
    match Record::read(top, path) {
        Err(Refusal::Unreadable(sentence)) => sentence.to_string(),
        other => panic!("{}: {other:?}", path.display()),
    }
}

/// `Record::read` includes a listed path only if it resolves inside the crate's source directory.
/// `Record::read` selects only listed sources.
#[test]
fn a_record_lists_each_crate_source_by_the_place_its_path_leads_to() {
    let sources = [
        "mod.rs",
        "live/leaf.rs",
        "live/second.rs",
        "live/unlisted.rs",
        "inner/x.rs",
        "inner/y.rs",
        "a dir/sp ace.rs",
    ];
    let (scratch, top) = checkout("built-places", &sources);
    symlink("live", top.join(SOURCES).join("linked")).expect("linked");
    written(&top.join("Cargo.toml"), b"", built(0));
    written(&scratch.0.join("outside/out.rs"), b"", built(0));
    let absolute = top.join(SOURCES).join("inner/y.rs");
    let away = scratch.0.join("outside/out.rs");
    let listed = [
        format!("{SOURCES}/mod.rs"),
        format!("{SOURCES}/inner/../live/leaf.rs"),
        format!("{SOURCES}/./inner/./x.rs"),
        format!("{SOURCES}/a\\ dir/sp\\ ace.rs"),
        format!("{SOURCES}/linked/second.rs"),
        absolute.to_str().expect("UTF-8").to_owned(),
        "Cargo.toml".to_owned(),
        format!("{SOURCES}/../Cargo.toml"),
        away.to_str().expect("UTF-8").to_owned(),
        "../outside/out.rs".to_owned(),
    ];
    let listed: Vec<&str> = listed.iter().map(String::as_str).collect();
    let path = record(&top, &listed);
    let read = Record::read(&top, &path).expect("the record reads");
    let held = [
        "mod.rs",
        "live/leaf.rs",
        "inner/x.rs",
        "a dir/sp ace.rs",
        "live/second.rs",
        "inner/y.rs",
    ];
    for source in held {
        assert!(read.lists(&format!("{SOURCES}/{source}")), "{source}");
    }
    let absent = [
        format!("{SOURCES}/live/unlisted.rs"),
        format!("{SOURCES}/linked/second.rs"),
        "Cargo.toml".to_owned(),
        "crates/kestrike/Cargo.toml".to_owned(),
        "../outside/out.rs".to_owned(),
    ];
    for file in absent {
        assert!(!read.lists(&file), "{file}");
    }
    assert_eq!(read.line().to_string(), path.to_str().expect("UTF-8"));
}

/// `Record::read` refuses a record whose rules name no `libkestrike-<hex>.rlib`: a test
/// executable's, a check's and another crate's. When a record contains both a library rule and
/// a test executable's rule, the record's sources are the library rule's paths alone.
#[test]
fn only_a_record_that_names_the_kernel_crates_library_is_read() {
    let (_scratch, top) = checkout("built-library", &["mod.rs", "unit_tests.rs"]);
    let source = format!("{SOURCES}/mod.rs");
    let test_only = format!("{SOURCES}/unit_tests.rs");
    let path = top.with_file_name("record.d");
    let rows = [
        ("a test executable", format!("kestrike-{DIGITS}")),
        ("a check", format!("libkestrike-{DIGITS}.rmeta")),
        ("another crate", format!("libkestrike_tools-{DIGITS}.rlib")),
        ("no digits", "libkestrike-.rlib".to_owned()),
        (
            "other digits",
            "libkestrike-0123456789ABCDEF.rlib".to_owned(),
        ),
        ("no lib", format!("kestrike-{DIGITS}.rlib")),
        ("a longer name", format!("libkestrike-{DIGITS}.rlib.d")),
    ];
    for (label, target) in rows {
        let text = text_for(&["kestrike-0.d", &target], &[&source, &test_only]);
        written(&path, text.as_bytes(), built(0));
        let expected = format!(
            "{} holds no rule whose target is libkestrike-<hex>.rlib, the kernel crate's library \
             as a build outside cfg(test) writes it",
            path.display()
        );
        assert_eq!(unreadable(&top, &path), expected, "{label}");
    }
    let executable = format!("kestrike-{DIGITS}");
    let mut text = text_for(&[&executable], &[&source, &test_only]);
    text.push_str(&text_for(&[&library()[1]], &[&source]));
    written(&path, text.as_bytes(), built(0));
    let read = Record::read(&top, &path).expect("the record reads");
    assert!(read.lists(&source));
    assert!(!read.lists(&test_only));
}

/// For an invalid record, `Record::read` reports the path and the defect. A file of exactly
/// [`BOUND`] bytes passes the size check and one more byte fails it.
#[test]
fn a_file_that_is_no_record_is_refused_with_its_sentence() {
    let (scratch, top) = checkout("built-refused", &["mod.rs"]);
    let source = format!("{SOURCES}/mod.rs");
    let path = scratch.0.join("record.d");
    let named = |reason: &str| format!("{} {reason}", path.display());
    assert_eq!(unreadable(&top, &path), named("is no regular file"));
    assert_eq!(unreadable(&top, &scratch.0), {
        format!("{} is no regular file", scratch.0.display())
    });
    let fifo = scratch.0.join("fifo");
    let name = CString::new(fifo.as_os_str().as_bytes()).expect("a path without NUL");
    // SAFETY: `name` is a NUL-terminated path that outlives the call, which reads it alone.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    assert_eq!(unreadable(&top, &fifo), {
        format!("{} is no regular file", fifo.display())
    });
    let whole = text_for(&[&library()[1]], &[&source]);
    let rule = "is no dependency file: line 3 is no rule";
    let rows: [(&[u8], &str); 6] = [
        (b"", "is empty"),
        (b"out.rlib: a.rs\n\xff\n", "is no UTF-8 text without a NUL"),
        (b"out.rlib: a.rs\n\0\n", "is no UTF-8 text without a NUL"),
        (b"out.d: a.rs\n\nno rule here\n", rule),
        (b"out.d: a.rs\n\n: a.rs\n", rule),
        (
            b"/d/libkestrike-0f.rlib: Cargo.toml\n",
            "lists no source under crates/kestrike/src",
        ),
    ];
    for (bytes, reason) in rows {
        written(&path, bytes, built(0));
        assert_eq!(unreadable(&top, &path), named(reason), "{bytes:?}");
    }
    let bound = usize::try_from(BOUND).expect("the bound fits");
    let mut padded = whole.into_bytes();
    padded.extend_from_slice(b"#");
    padded.resize(bound, b'x');
    written(&path, &padded, built(0));
    let read = Record::read(&top, &path).expect("a record of the bound's size reads");
    assert!(read.lists(&source));
    padded.push(b'x');
    written(&path, &padded, built(0));
    assert_eq!(unreadable(&top, &path), {
        named("is larger than 16777216 bytes")
    });
}

/// `Record::read` returns [`Refusal::Outside`] for a listed path whose text starts with the
/// crate's source directory and leaves the checkout through `..` or a symlink. When the record
/// names the outside file by its absolute path or by `../outside/out.rs`, `Record::read` skips
/// that entry.
#[test]
fn a_listed_crate_path_that_leaves_the_checkout_is_refused() {
    let (scratch, top) = checkout("built-outside", &["mod.rs"]);
    let outside = scratch.0.join("outside");
    written(&outside.join("out.rs"), b"", built(0));
    symlink(&outside, top.join(SOURCES).join("away")).expect("linked");
    let source = format!("{SOURCES}/mod.rs");
    let climbs = format!("{SOURCES}/../../../../outside/out.rs");
    let linked = format!("{SOURCES}/away/out.rs");
    let rows = [
        (&climbs, "holds a .. component"),
        (&linked, "leaves the checkout through a link"),
    ];
    for (listed, reason) in rows {
        let path = record(&top, &[&source, listed]);
        let expected = format!("{}: the listed path {listed} {reason}", path.display());
        match Record::read(&top, &path) {
            Err(Refusal::Outside(outside)) => assert_eq!(outside.to_string(), expected),
            other => panic!("{listed}: {other:?}"),
        }
    }
    let absolute = outside.join("out.rs");
    let absolute = absolute.to_str().expect("UTF-8");
    let path = record(&top, &[&source, absolute, "../outside/out.rs"]);
    let read = Record::read(&top, &path).expect("the record reads");
    assert!(read.lists(&source));
}

/// A record is stale when a source it lists is newer than the record or has no status, and its
/// line names the first such source in the record's order. A stale record lists no file. In the
/// control every source is as old as the record, and the record lists each.
#[test]
fn a_record_older_than_a_source_it_lists_is_stale() {
    let (_scratch, top) = checkout("built-stale", &["a.rs", "b.rs", "c.rs"]);
    let [a, b, c, gone] =
        ["a.rs", "b.rs", "c.rs", "gone.rs"].map(|name| format!("{SOURCES}/{name}"));
    let path = record(&top, &[&a, &c, &b]);
    let fresh = Record::read(&top, &path).expect("the record reads");
    assert!(fresh.lists(&a) && fresh.lists(&b) && fresh.lists(&c));
    let stale = |source: &str| {
        format!(
            "{}: stale and not used, since {source} is newer than the record or cannot be inspected",
            path.display()
        )
    };
    written(&top.join(&b), b"", built(1));
    let read = Record::read(&top, &path).expect("the record reads");
    assert_eq!(read.line().to_string(), stale(&b));
    assert!(!read.lists(&a) && !read.lists(&b) && !read.lists(&c));
    written(&top.join(&c), b"", built(2));
    let read = Record::read(&top, &path).expect("the record reads");
    assert_eq!(read.line().to_string(), stale(&c));
    written(&top.join(&b), b"", built(0));
    written(&top.join(&c), b"", built(0));
    let path = record(&top, &[&a, &gone, &b]);
    let read = Record::read(&top, &path).expect("the record reads");
    assert_eq!(read.line().to_string(), stale(&gone));
    assert!(!read.lists(&a));
}

#[test]
fn the_help_gives_the_bound_on_a_record_its_constant() {
    let help = include_str!("../tools/weaken_orderings/help.md");
    let folded = help.split_whitespace().collect::<Vec<_>>().join(" ");
    let bound = format!("requires a regular file of at most {BOUND} bytes");
    assert!(folded.contains(&bound), "{bound}");
}
