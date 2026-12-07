use std::ffi::{CString, OsStr};
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::{BOUND, Record, Refusal};
use crate::paths::tests::Scratch;

const SOURCES: &str = "crates/kestrike/src";
const DIGITS: &str = "0123456789abcdef";
const UNRULED: &str = "is no dependency file of one build: line";
const NO_LIBRARY: &str =
    "holds no rule for libkestrike-<hex>.rlib, the output of a build of the kernel crate's library";

/// `built(later)` is `later` minutes after the record's modification time.
fn built(later: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + 60 * later)
}

fn written(path: &Path, text: &[u8], time: SystemTime) {
    fs::create_dir_all(path.parent().expect("a file has a parent")).expect("made");
    fs::write(path, text).expect("the file is written");
    let file = fs::File::options().write(true).open(path).expect("opens");
    file.set_modified(time).expect("the time is set");
}

/// `retimed` sets the symlink's own modification time to `time`.
fn retimed(link: &Path, time: SystemTime) {
    let name = CString::new(link.as_os_str().as_bytes()).expect("a path without NUL");
    let since = time
        .duration_since(SystemTime::UNIX_EPOCH)
        .expect("a time after 1970");
    let stamp = libc::timespec {
        tv_sec: libc::time_t::try_from(since.as_secs()).expect("the seconds fit"),
        tv_nsec: i32::try_from(since.subsec_nanos())
            .expect("below a billion")
            .into(),
    };
    let times = [stamp; 2];
    // SAFETY: `name` is a NUL-terminated path and `times` holds the two times the call reads;
    // both outlive the call.
    let set = unsafe {
        libc::utimensat(
            libc::AT_FDCWD,
            name.as_ptr(),
            times.as_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    assert_eq!(set, 0, "{}: {}", link.display(), io::Error::last_os_error());
}

/// `linked` makes `link` a link to `target` whose own modification time is the record's,
/// `built(0)`, as a link that stood at the build has it.
fn linked(target: impl AsRef<Path>, link: &Path) {
    symlink(target, link).expect("linked");
    retimed(link, built(0));
}

/// Callers must keep the returned `Scratch` alive while using `top`; dropping it removes the
/// checkout. The `a checkout` component of `top` contains a space.
fn checkout(label: &str, sources: &[&str]) -> (Scratch, PathBuf) {
    let scratch = Scratch::new(label);
    let top = scratch.0.join("a checkout/top");
    for source in sources {
        written(&top.join(SOURCES).join(source), b"", built(0));
    }
    (scratch, top)
}

/// The spelling rustc gives `path` in a record: each space as `\ `.
fn spelled(path: &Path) -> String {
    path.to_str().expect("UTF-8").replace(' ', "\\ ")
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

/// `answer` reads a record of `crates/kestrike/src/a.rs` and `listed` against `root`. It returns
/// `fresh` for a record that lists that source and names itself alone in its line, and `stale`
/// for a record that omits `crates/kestrike/src/a.rs` and names `listed` as newer after
/// converting escaped spaces to spaces.
fn answer(root: &Path, top: &Path, listed: &str) -> &'static str {
    let a = format!("{SOURCES}/a.rs");
    let path = record(top, &[&a, listed]);
    let read = Record::read(root, &path).expect("the record reads");
    let line = read.line().to_string();
    let fresh = line == path.to_str().expect("UTF-8");
    let named = line.contains(&format!("since {} is newer", listed.replace("\\ ", " ")));
    assert!(
        read.lists(&a) == fresh && named != fresh,
        "{listed}: {line}"
    );
    if fresh { "fresh" } else { "stale" }
}

/// `Record::read` includes a listed path only if it resolves inside the crate's source directory.
/// `Record::read` selects only listed sources. The name `x\` ends in a backslash ahead of the
/// next path, and the record's per-file rules keep the two names apart.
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
        "x\\",
        "end:",
    ];
    let (scratch, top) = checkout("built-places", &sources);
    written(&top.join("odd\\"), b"", built(0));
    written(&top.join("#top.rs"), b"", built(0));
    linked("live", &top.join(SOURCES).join("linked"));
    written(&top.join("Cargo.toml"), b"", built(0));
    written(&top.join("crates/kestrike/Cargo.toml"), b"", built(0));
    written(&scratch.0.join("outside/out.rs"), b"", built(0));
    let absolute = spelled(&top.join(SOURCES).join("inner/y.rs"));
    let away = spelled(&scratch.0.join("outside/out.rs"));
    let listed = [
        format!("{SOURCES}/mod.rs"),
        format!("{SOURCES}/x\\"),
        format!("{SOURCES}/inner/../live/leaf.rs"),
        format!("{SOURCES}/./inner/./x.rs"),
        format!("{SOURCES}/a\\ dir/sp\\ ace.rs"),
        format!("{SOURCES}/linked/second.rs"),
        absolute,
        "Cargo.toml".to_owned(),
        format!("{SOURCES}/../Cargo.toml"),
        away,
        "../../outside/out.rs".to_owned(),
        "#top.rs".to_owned(),
        "odd\\".to_owned(),
        format!("{SOURCES}/live/second.rs"),
        format!("{SOURCES}/end:"),
    ];
    let listed: Vec<&str> = listed.iter().map(String::as_str).collect();
    let path = record(&top, &listed);
    let read = Record::read(&top, &path).expect("the record reads");
    let held = [
        "mod.rs",
        "x\\",
        "live/leaf.rs",
        "inner/x.rs",
        "a dir/sp ace.rs",
        "live/second.rs",
        "inner/y.rs",
        "end:",
    ];
    for source in held {
        assert!(read.lists(&format!("{SOURCES}/{source}")), "{source}");
    }
    let absent = [
        format!("{SOURCES}/live/unlisted.rs"),
        format!("{SOURCES}/linked/second.rs"),
        format!("{SOURCES}/x\\ {SOURCES}/inner/../live/leaf.rs"),
        "Cargo.toml".to_owned(),
        "crates/kestrike/Cargo.toml".to_owned(),
        "../../outside/out.rs".to_owned(),
    ];
    for file in absent {
        assert!(!read.lists(&file), "{file}");
    }
    assert_eq!(read.line().to_string(), path.to_str().expect("UTF-8"));
}

/// `Record::read` refuses a record whose outputs name no `libkestrike-<hex>.rlib`: a test
/// executable's, a check's and another crate's. `Record::read` rejects `: ` within an output
/// name: in a directory component, behind a listed name that ends in a colon, and behind another
/// output that lists a name like the library's. It refuses a file that joins the rules of two
/// units.
#[test]
fn only_a_record_that_names_the_kernel_crates_library_is_read() {
    let (_scratch, top) = checkout("built-library", &["mod.rs", "unit_tests.rs"]);
    let source = format!("{SOURCES}/mod.rs");
    let test_only = format!("{SOURCES}/unit_tests.rs");
    let path = top.with_file_name("record.d");
    let named = |reason: &str| format!("{} {reason}", path.display());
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
        (
            "a directory of that name",
            format!("libkestrike-{DIGITS}.rlib/out"),
        ),
    ];
    for (label, target) in rows {
        let text = text_for(&["kestrike-0.d", &target], &[&source, &test_only]);
        written(&path, text.as_bytes(), built(0));
        assert_eq!(unreadable(&top, &path), named(NO_LIBRARY), "{label}");
    }
    let refused = [
        format!("/d/a: b/libkestrike-{DIGITS}.rlib: {source}\n\n{source}:\n"),
        format!("/d/libkestrike-{DIGITS}.rlib: {SOURCES}/end: {source}\n\n{source}:\n"),
        format!("/d/kestrike-{DIGITS}: /x/libkestrike-{DIGITS}.rlib: {source}\n\n{source}:\n"),
        format!("/d/libkestrike-0f.rmeta: x/libkestrike-0f.rlib: {source}\n\n{source}:\n"),
    ];
    for text in refused {
        written(&path, text.as_bytes(), built(0));
        let expected = named(&format!("{UNRULED} 1 is no rule"));
        assert_eq!(unreadable(&top, &path), expected, "{text}");
    }
    let text = text_for(&[&library()[1]], &[&source]);
    written(&path, text.as_bytes(), built(0));
    let read = Record::read(&top, &path).expect("the record reads");
    assert!(read.lists(&source) && !read.lists(&test_only));
    let executable = format!("kestrike-{DIGITS}");
    let mut text = text_for(&[&executable], &[&source, &test_only]);
    text.push_str(&text_for(&[&library()[1]], &[&source]));
    written(&path, text.as_bytes(), built(0));
    assert_eq!(
        unreadable(&top, &path),
        named(&format!("{UNRULED} 1 is no rule"))
    );
}

/// For an invalid record, `Record::read` reports the path and the defect. A file of exactly
/// [`BOUND`] bytes passes the size check and one more byte fails it. A record that names no crate
/// source is refused where its one listed file is as old as the record, missing, newer than the
/// record or the crate's source directory itself. `Record::read` rejects a fresh record when its
/// only path starts under the source directory but resolves to a file outside it.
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
    let long = scratch.0.join("n".repeat(256));
    let failed = format!("{} cannot be read: ", long.display());
    let sentence = unreadable(&top, &long);
    assert!(sentence.starts_with(&failed), "{sentence}");
    written(&top.join("Cargo.toml"), b"", built(0));
    let whole = text_for(&[&library()[1]], &[&source]);
    written(&top.join("newer.rs"), b"", built(1));
    let unsourced = "lists no source under crates/kestrike/src".to_owned();
    let unruled = |line: usize| format!("{UNRULED} {line} is no rule");
    let rows: [(&[u8], String); 14] = [
        (b"", "is empty".to_owned()),
        (
            b"out.rlib: a.rs\n\xff\n",
            "is no UTF-8 text without a NUL".to_owned(),
        ),
        (
            b"out.rlib: a.rs\n\0\n",
            "is no UTF-8 text without a NUL".to_owned(),
        ),
        (b"out.d: a.rs\n\na.rs:\nno rule here\n", unruled(4)),
        (b"out.d: a.rs\n\na.rs:\n:\n", unruled(4)),
        (b"out.d: a.rs b.rs\n\na.rs:\n", unruled(1)),
        (b"out.d: a.rs\n\na.rs:\nb.rs:\n", unruled(1)),
        (b"out.d: a b.rs\n\na b.rs:\n", unruled(3)),
        (
            b"/d/libkestrike-0f.rlib: crates/kestrike/src/mod.rs /opt/custom tools/backend.so\n\n\
              crates/kestrike/src/mod.rs:\n/opt/custom tools/backend.so:\n",
            unruled(4),
        ),
        (
            b"/d/libkestrike-0f.rlib: Cargo.toml\n\nCargo.toml:\n",
            unsourced.clone(),
        ),
        (
            b"/d/libkestrike-0f.rlib: gone.rs\n\ngone.rs:\n",
            unsourced.clone(),
        ),
        (
            b"/d/libkestrike-0f.rlib: newer.rs\n\nnewer.rs:\n",
            unsourced.clone(),
        ),
        (
            b"/d/libkestrike-0f.rlib: crates/kestrike/src/../../../Cargo.toml\n\n\
              crates/kestrike/src/../../../Cargo.toml:\n",
            unsourced.clone(),
        ),
        (
            b"/d/libkestrike-0f.rlib: crates/kestrike/src\n\ncrates/kestrike/src:\n",
            unsourced,
        ),
    ];
    for (bytes, reason) in rows {
        written(&path, bytes, built(0));
        assert_eq!(unreadable(&top, &path), named(&reason), "{bytes:?}");
    }
    let bound = usize::try_from(BOUND).expect("the bound fits");
    let mut padded = whole.into_bytes();
    padded.extend_from_slice(b"# ");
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
/// crate's source directory and leaves the checkout through `..` or a symlink, ends in a link
/// loop, or holds a component the walk cannot inspect. When the record names the outside file by
/// its absolute path or by `../../outside/out.rs`, `Record::read` skips that entry.
#[test]
fn a_listed_crate_path_that_leaves_the_checkout_is_refused() {
    let (scratch, top) = checkout("built-outside", &["mod.rs"]);
    let outside = scratch.0.join("outside");
    written(&outside.join("out.rs"), b"", built(0));
    symlink(&outside, top.join(SOURCES).join("away")).expect("linked");
    symlink("loop.rs", top.join(SOURCES).join("loop.rs")).expect("linked");
    symlink("loop.rs", outside.join("loop.rs")).expect("linked");
    symlink("mod.rs", top.join(SOURCES).join("far0")).expect("linked");
    for at in 1..60 {
        let link = top.join(SOURCES).join(format!("far{at}"));
        symlink(format!("far{}", at - 1), link).expect("linked");
    }
    let source = format!("{SOURCES}/mod.rs");
    let unknown = "cannot be followed to a place under the checkout";
    let rows = [
        (
            format!("{SOURCES}/../../../../../outside/out.rs"),
            "holds a .. component",
        ),
        (
            format!("{SOURCES}/away/out.rs"),
            "leaves the checkout through a link",
        ),
        (format!("{SOURCES}/loop.rs"), unknown),
        (
            format!("{SOURCES}/../../../../../outside/loop.rs"),
            "holds a .. component",
        ),
        (format!("{SOURCES}/{}/x.rs", "n".repeat(256)), unknown),
        (format!("{SOURCES}/far59"), unknown),
    ];
    for (listed, reason) in rows {
        let path = record(&top, &[&source, &listed]);
        let expected = format!("{}: the listed path {listed} {reason}", path.display());
        match Record::read(&top, &path) {
            Err(Refusal::Outside(outside)) => assert_eq!(outside.to_string(), expected),
            other => panic!("{listed}: {other:?}"),
        }
    }
    let absolute = spelled(&outside.join("out.rs"));
    let skipped = ["../../outside/out.rs", "../../outside/loop.rs"];
    let path = record(&top, &[&source, &absolute, skipped[0], skipped[1]]);
    let read = Record::read(&top, &path).expect("the record reads");
    assert!(read.lists(&source));
}

/// `Record::read` lists the sources under the place `crates/kestrike/src` resolves to when that
/// directory is a link to a directory inside the checkout.
#[test]
fn a_linked_source_directory_inside_the_checkout_keeps_its_record() {
    let scratch = Scratch::new("built-linked");
    let top = scratch.0.join("top");
    written(&top.join("real/src/mod.rs"), b"", built(0));
    fs::create_dir_all(top.join("crates/kestrike")).expect("made");
    linked("../../real/src", &top.join(SOURCES));
    let path = record(&top, &[&format!("{SOURCES}/mod.rs")]);
    let read = Record::read(&top, &path).expect("the record reads");
    assert!(read.lists("real/src/mod.rs"));
    assert!(!read.lists(&format!("{SOURCES}/mod.rs")));
}

/// A record is stale when a file it lists inside the checkout is newer than the record, is no
/// regular file or has no status by its listed spelling, and its line names the first such path
/// as the record spells it. A stale record lists no file. A fresh record lists sources whose timestamps
/// precede or equal its own.
#[test]
fn a_record_older_than_a_source_it_lists_is_stale() {
    let (_scratch, top) = checkout("built-stale", &["a.rs", "b.rs", "c.rs", "gone/x"]);
    let [a, b, c, gone] =
        ["a.rs", "b.rs", "c.rs", "gone.rs"].map(|name| format!("{SOURCES}/{name}"));
    let earlier = built(0) - Duration::from_secs(60);
    written(&top.join(&a), b"", earlier);
    written(&top.join("Cargo.toml"), b"", built(0));
    let through = format!("{SOURCES}/gone/../c.rs");
    let path = record(&top, &[&a, &through, &b, "Cargo.toml"]);
    let fresh = Record::read(&top, &path).expect("the record reads");
    assert!(fresh.lists(&a) && fresh.lists(&b) && fresh.lists(&c));
    let stale = |source: &str| {
        format!(
            "{}: stale and not used, since {source} is newer than the record or cannot be inspected",
            path.display()
        )
    };
    let read = || Record::read(&top, &path).expect("the record reads");
    written(&top.join(&b), b"", built(1));
    assert_eq!(read().line().to_string(), stale(&b));
    assert!(!read().lists(&a) && !read().lists(&b) && !read().lists(&c));
    let copy = top.with_file_name("copy.d");
    written(&copy, &fs::read(&path).expect("reads"), built(2));
    let copied = Record::read(&top, &copy).expect("the copy reads");
    assert!(copied.lists(&a) && copied.lists(&b) && copied.lists(&c));
    written(&top.join(&c), b"", built(2));
    assert_eq!(read().line().to_string(), stale(&through));
    written(&top.join(&b), b"", built(0));
    written(&top.join(&c), b"", built(0));
    assert!(read().lists(&c));
    written(&top.join("Cargo.toml"), b"", built(1));
    assert_eq!(read().line().to_string(), stale("Cargo.toml"));
    written(&top.join("Cargo.toml"), b"", built(0));
    fs::remove_dir_all(top.join(SOURCES).join("gone")).expect("removed");
    assert_eq!(read().line().to_string(), stale(&through));
    fs::create_dir_all(top.join(SOURCES).join("gone")).expect("made");
    assert!(read().lists(&c));
    fs::remove_file(top.join(&b)).expect("removed");
    fs::create_dir(top.join(&b)).expect("made");
    let directory = fs::File::open(top.join(&b)).expect("opens");
    directory.set_modified(built(0)).expect("the time is set");
    assert_eq!(read().line().to_string(), stale(&b));
    fs::remove_dir(top.join(&b)).expect("removed");
    written(&top.join(&b), b"", built(0));
    let chain = |links: usize| {
        let directory = top.join(format!("chain{links}"));
        fs::create_dir(&directory).expect("made");
        linked(top.join(&a), &directory.join("l0"));
        for at in 1..links {
            linked(format!("l{}", at - 1), &directory.join(format!("l{at}")));
        }
        format!("chain{links}/l{}", links - 1)
    };
    let (short, long) = (chain(5), chain(60));
    let path = record(&top, &[&b, &short]);
    let read = Record::read(&top, &path).expect("the record reads");
    assert!(read.lists(&a) && read.lists(&b));
    let path = record(&top, &[&b, &long]);
    let read = Record::read(&top, &path).expect("the record reads");
    assert_eq!(read.line().to_string(), stale(&long));
    let closed = top.join("closed");
    written(&closed.join("x.rs"), b"", built(1));
    let path = record(&top, &[&b, "closed/x.rs"]);
    let read = Record::read(&top, &path).expect("the record reads");
    assert_eq!(read.line().to_string(), stale("closed/x.rs"));
    written(&closed.join("x.rs"), b"", built(0));
    assert!(
        Record::read(&top, &path)
            .expect("the record reads")
            .lists(&b)
    );
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).expect("closed");
    if fs::metadata(closed.join("x.rs")).is_err() {
        let read = Record::read(&top, &path).expect("the record reads");
        assert_eq!(read.line().to_string(), stale("closed/x.rs"));
        let path = record(&top, &[&b, &spelled(&closed.join("x.rs"))]);
        let read = Record::read(&top, &path).expect("the record reads");
        let absolute = closed.join("x.rs");
        assert_eq!(
            read.line().to_string(),
            stale(absolute.to_str().expect("UTF-8"))
        );
        let through = format!("{SOURCES}/../../../closed/../{b}");
        let path = record(&top, &[&through]);
        let read = Record::read(&top, &path).expect("the record reads");
        assert_eq!(read.line().to_string(), stale(&through));
    } else {
        println!("this process searches a directory of mode 000: the row is skipped");
    }
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o700)).expect("opened");
    let unnamed = top.join(SOURCES).join(OsStr::from_bytes(b"\xff.rs"));
    written(&unnamed, b"", built(1));
    linked(&unnamed, &top.join(SOURCES).join("alias.rs"));
    let alias = format!("{SOURCES}/alias.rs");
    let path = record(&top, &[&a, &alias, &b]);
    let read = Record::read(&top, &path).expect("the record reads");
    assert_eq!(read.line().to_string(), stale(&alias));
    let path = record(&top, &[&a, &gone, &c]);
    let read = Record::read(&top, &path).expect("the record reads");
    assert_eq!(read.line().to_string(), stale(&gone));
    assert!(!read.lists(&a));
    linked(&unnamed, &top.join("side.rs"));
    written(&top.join("Cargo.toml"), b"", built(1));
    let above = format!("{SOURCES}/../../../Cargo.toml");
    for listed in [alias.as_str(), "side.rs", above.as_str()] {
        let path = record(&top, &[listed]);
        let read = Record::read(&top, &path).expect("the record reads");
        assert_eq!(read.line().to_string(), stale(listed));
    }
}

/// For a listed path spelled outside the crate's source directory, `Record::read` skips the path
/// if its lexical normal form, joined to the top, lies outside the top and the kernel places it
/// outside the top too: a missing file there
/// leaves the record fresh. `Record::read` checks each remaining path's status using its listed
/// spelling, and the record's line names the listed path where that status fails: a missing
/// file, a link loop, a chain of 5 or of 60 links to a name past the system's length limit, and
/// a `..` behind a removed link. A link to a file outside the checkout, with the link's own time
/// at the record's, keeps the record fresh until that file or the link is newer than the record.
#[test]
fn a_path_outside_the_crate_s_spelling_is_skipped_by_its_text_or_read_by_its_status() {
    let (scratch, top) = checkout("built-status", &["a.rs"]);
    let a = format!("{SOURCES}/a.rs");
    let file = top.with_file_name(format!("kestrike-{DIGITS}.d"));
    let fresh = file.to_str().expect("UTF-8").to_owned();
    let stale = |listed: &str| {
        let listed = listed.replace("\\ ", " ");
        format!(
            "{fresh}: stale and not used, since {listed} is newer than the record or cannot be inspected"
        )
    };
    let line = |listed: &str| {
        let path = record(&top, &[&a, listed]);
        let read = Record::read(&top, &path).expect("the record reads");
        assert_eq!(read.lists(&a), read.line().to_string() == fresh, "{listed}");
        read.line().to_string()
    };
    written(&top.join("closed/x.rs"), b"", built(0));
    written(
        &top.with_file_name("top-closed").join("x.rs"),
        b"",
        built(0),
    );
    let under = spelled(&top);
    let directories = [
        (format!("{under}/closed"), true),
        (format!("{under}/../top/./closed"), true),
        ("../top/closed".to_owned(), true),
        ("crates/../../top/closed".to_owned(), true),
        (format!("{under}-closed"), false),
        (format!("{under}/../top-closed"), false),
        ("../top-closed".to_owned(), false),
    ];
    for (directory, inside) in directories {
        assert_eq!(line(&format!("{directory}/x.rs")), fresh, "{directory}");
        let gone = format!("{directory}/gone.rs");
        let expected = if inside { stale(&gone) } else { fresh.clone() };
        assert_eq!(line(&gone), expected, "{directory}");
    }
    let chain = |name: &str, links: usize, end: &str| {
        fs::create_dir(top.join(name)).expect("made");
        linked(end, &top.join(name).join("l0"));
        for at in 1..links {
            linked(
                format!("l{}", at - 1),
                &top.join(name).join(format!("l{at}")),
            );
        }
        format!("{name}/l{}", links - 1)
    };
    let long = "n".repeat(256);
    assert_eq!(line(&chain("near", 5, "../closed/x.rs")), fresh);
    for (name, links) in [("short", 5), ("far", 60)] {
        let listed = chain(name, links, &long);
        assert_eq!(line(&listed), stale(&listed));
    }
    linked("loop.rs", &top.join("loop.rs"));
    assert_eq!(line("loop.rs"), stale("loop.rs"));
    let outside = scratch.0.join("outside/out.rs");
    written(&outside, b"", built(0));
    written(&top.join("data/subdir/x.rs"), b"", built(0));
    written(&top.join("data/payload"), b"", built(0));
    fs::create_dir(top.join("cache")).expect("made");
    linked("../data/subdir", &top.join("cache/into"));
    linked(&outside, &top.join("cache/payload"));
    let through = "cache/into/../payload";
    assert_eq!(line(through), fresh);
    written(&top.join("data/payload"), b"", built(1));
    assert_eq!(line(through), stale(through));
    written(&top.join("data/payload"), b"", built(0));
    assert_eq!(line(through), fresh);
    fs::remove_file(top.join("cache/into")).expect("removed");
    assert_eq!(line(through), stale(through));
    assert_eq!(line("cache/payload"), fresh);
    retimed(&top.join("cache/payload"), built(1));
    assert_eq!(line("cache/payload"), stale("cache/payload"));
    retimed(&top.join("cache/payload"), built(0));
    assert_eq!(line("cache/payload"), fresh);
    written(&outside, b"", built(1));
    assert_eq!(line("cache/payload"), stale("cache/payload"));
}

/// `d` is a link to `sub/deep`, so the listed path `d/../../input.rs` leaves the top by its text
/// but resolves to the top's `input.rs`: the record is fresh while that file is as
/// old as the record and stale once the file is newer, is removed or lies in a missing
/// directory, and where the path names a FIFO as old as the record. The same spellings with one more `..` end outside
/// the top, where a missing and a newer file leave the record fresh. A top given through a link
/// whose own time is later than the record's gives the same result for a relative path and an
/// absolute path spelled under that top. An absolute path spelled through that link and read
/// against the top's own path makes the record stale. A record whose only listed path uses
/// `d/../../` as a relative prefix for the path of a crate source lists that source.
/// `../side/S1/m` and `../side/L1/m` pass five links beside the top whose targets hold 2 and 200
/// pairs of `d/..`, and end at a link to the top's `input.rs`. The first is fresh with that file
/// as old as the record and stale with it newer. The second is stale for both: `walked` stops
/// where its spelling passes the path length limit, and `fs::canonicalize` places the path under
/// the top.
#[test]
fn a_path_whose_text_leaves_the_top_is_read_where_the_kernel_places_it() {
    let (scratch, top) = checkout("built-placed", &["a.rs"]);
    fs::create_dir_all(top.join("sub/deep")).expect("made");
    linked("sub/deep", &top.join("d"));
    let alias = scratch.0.join("alias");
    symlink(&top, &alias).expect("linked");
    retimed(&alias, built(1));
    let under = |root: &Path| format!("{}/d/../../input.rs", spelled(root));
    let rows = [
        (top.as_path(), "d/../../input.rs".to_owned()),
        (top.as_path(), under(&top)),
        (alias.as_path(), "d/../../input.rs".to_owned()),
        (alias.as_path(), under(&alias)),
    ];
    for (root, listed) in &rows {
        written(&top.join("input.rs"), b"", built(0));
        assert_eq!(answer(root, &top, listed), "fresh", "{listed}");
        written(&top.join("input.rs"), b"", built(1));
        assert_eq!(answer(root, &top, listed), "stale", "{listed}");
        fs::remove_file(top.join("input.rs")).expect("removed");
        assert_eq!(answer(root, &top, listed), "stale", "{listed}");
    }
    written(&top.join("input.rs"), b"", built(0));
    assert_eq!(answer(&top, &top, &under(&alias)), "stale");
    assert_eq!(answer(&top, &top, "d/../../gone/input.rs"), "stale");
    assert_eq!(answer(&top, &top, "d/../../../gone/input.rs"), "fresh");
    written(&top.with_file_name("input.rs"), b"", built(1));
    assert_eq!(answer(&top, &top, "d/../../../input.rs"), "fresh");
    let name = CString::new(top.join("pipe").as_os_str().as_bytes()).expect("a path without NUL");
    // SAFETY: `name` is a NUL-terminated path that outlives the call, which reads it alone.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    retimed(&top.join("pipe"), built(0));
    assert_eq!(answer(&top, &top, "d/../../pipe"), "stale");
    let side = top.with_file_name("side");
    fs::create_dir_all(side.join("d")).expect("made");
    linked("../../top/input.rs", &side.join("d/m"));
    for (family, pairs) in [("S", 2), ("L", 200)] {
        for at in 1..=5 {
            let next = match at {
                5 => "d".to_owned(),
                _ => format!("{family}{}", at + 1),
            };
            let target = format!("{}{next}", "d/../".repeat(pairs));
            linked(target, &side.join(format!("{family}{at}")));
        }
    }
    for (later, short) in [(0, "fresh"), (1, "stale")] {
        written(&top.join("input.rs"), b"", built(later));
        assert_eq!(answer(&top, &top, "../side/S1/m"), short);
        assert_eq!(answer(&top, &top, "../side/L1/m"), "stale");
    }
    linked("../../top", &side.join("d/in"));
    linked("nowhere", &side.join("dangling"));
    for listed in ["../side/S1/in/missing.rs", "../side/L1/in/missing.rs"] {
        assert_eq!(answer(&top, &top, listed), "stale", "{listed}");
    }
    assert_eq!(answer(&top, &top, "../side/dangling"), "fresh");
    written(&top.join("input.rs"), b"", built(0));
    assert_eq!(answer(&top, &top, "d/../../input.rs/"), "stale");
    linked("../top/input.rs", &side.join("alias"));
    assert_eq!(answer(&top, &top, "../side/alias/"), "stale");
    let a = format!("{SOURCES}/a.rs");
    let only = record(&top, &[&format!("d/../../{a}")]);
    let read = Record::read(&top, &only).expect("the record reads");
    let line = read.line().to_string();
    assert!(read.lists(&a) && line == only.to_str().expect("UTF-8"));
}

/// The test assumes a 4,096-byte path limit. With 0 or 3 trailing `/.` components on `top`, or
/// enough to pad `top` to 3,998 or 3,999 bytes, `Record::read` reports a fresh record for the
/// absolute source path under `top`. `side/a` and `side/bridge` are links beside the top as old
/// as the record, and the kernel follows the absolute listed path `BASE/./…/top/../side/a` to
/// the top's `input.rs`. With that file missing the record is stale for the path spelled with no
/// `./`, with 3 and with enough to bring the path within 3 bytes of the limit, where `walked`
/// stops at a spelling of its own past the limit. With the file as old as the record, the two
/// short spellings are fresh and the long one is stale. `L1/../../outside.rs` passes five links
/// of the top with targets of 200 pairs of `e/..` and ends at a file beside the top: `walked`
/// stops at a spelling past the limit and the record is stale. `../side/S1/../../outside.rs` and
/// `../side/K1/../../outside.rs` pass six links beside the top, with targets of 2 and of 140
/// pairs of `pad/..`, then `late`, a link of the top, and end at that file beside the top. The
/// first is fresh while `late` is as old as the record and stale once `late` is newer; the
/// second is stale for both.
#[cfg(target_os = "linux")]
#[test]
fn a_walk_whose_own_spelling_passes_the_path_limit_makes_the_record_stale() {
    let (_scratch, top) = checkout("built-limit", &["a.rs"]);
    let long = top.join(format!("{}.rs", "n".repeat(200)));
    written(&long, b"", built(0));
    let padding = 3_999_usize.saturating_sub(top.as_os_str().len()) / 2;
    for dots in [0, 3, padding] {
        let root = PathBuf::from(format!("{}{}", top.display(), "/.".repeat(dots)));
        assert_eq!(answer(&root, &top, &spelled(&long)), "fresh", "{dots}");
    }
    fs::create_dir_all(top.join("sub/deep")).expect("made");
    let base = top.parent().expect("the top stands in a directory");
    let side = base.join("side");
    fs::create_dir_all(side.join("pad")).expect("made");
    linked("bridge/../../input.rs", &side.join("a"));
    linked("../top/sub/deep", &side.join("bridge"));
    let tail = "top/../side/a";
    let padding = (4_094 - base.as_os_str().len() - 1 - tail.len()) / 2;
    let padded = |dots: usize| format!("{}/{}{tail}", spelled(base), "./".repeat(dots));
    let whole = base.as_os_str().len() + 1 + 2 * padding + tail.len();
    assert!((4_093..=4_094).contains(&whole), "{whole}");
    for dots in [padding, 3, 0] {
        assert_eq!(answer(&top, &top, &padded(dots)), "stale", "{dots}");
    }
    written(&top.join("input.rs"), b"", built(0));
    for (dots, expected) in [(padding, "stale"), (3, "fresh"), (0, "fresh")] {
        assert_eq!(answer(&top, &top, &padded(dots)), expected, "{dots}");
    }
    fs::create_dir(top.join("e")).expect("made");
    for at in 1..=5 {
        let next = match at {
            5 => "e".to_owned(),
            _ => format!("L{}", at + 1),
        };
        linked(
            format!("{}{next}", "e/../".repeat(200)),
            &top.join(format!("L{at}")),
        );
    }
    written(&base.join("outside.rs"), b"", built(0));
    assert_eq!(answer(&top, &top, "L1/../../outside.rs"), "stale");
    linked("sub", &top.join("late"));
    for (family, pairs) in [("S", 2), ("K", 140)] {
        for at in 1..=6 {
            let next = match at {
                6 => "../top/late".to_owned(),
                _ => format!("{family}{}", at + 1),
            };
            let target = format!("{}{next}", "pad/../".repeat(pairs));
            linked(target, &side.join(format!("{family}{at}")));
        }
    }
    for (later, short) in [(0, "fresh"), (1, "stale")] {
        retimed(&top.join("late"), built(later));
        assert_eq!(answer(&top, &top, "../side/S1/../../outside.rs"), short);
        assert_eq!(answer(&top, &top, "../side/K1/../../outside.rs"), "stale");
    }
}

/// `d` is a link to `sub/deep`. `d/../../../side/../top/input.rs` passes the directory `side`
/// beside the top and reads the top's `input.rs`. With `side` removed the record is stale, with
/// `input.rs` present and with it removed: the kernel places the path's prefix above the top,
/// and the names behind that prefix lead to the top's `input.rs` by their text.
/// `d/../../../gone/input.rs` leads outside the top and leaves the record fresh.
/// `d/../../../top/far/x.rs`, where `far` is a link in the top to a missing directory outside
/// it, makes the record stale: the longest prefix of the path that the kernel places is the top.
/// `ext` is a link above the top whose target passes the top's `under` and a `..`: the
/// record is fresh while `under` is a directory and stale once `under` is a regular file. With
/// `d` made
/// anew as a link to `sub`, `d/../../input.rs` resolves to a file above the top as old as the
/// record: the record is stale
/// while the link's own time is later than the record's and fresh once the link has the
/// record's modification time. With `d` a regular file the kernel cannot traverse `d` to
/// resolve `..`, so the record is stale.
#[test]
fn a_path_the_kernel_no_longer_follows_into_the_top_makes_the_record_stale() {
    let (_scratch, top) = checkout("built-moved", &["a.rs"]);
    fs::create_dir_all(top.join("sub/deep")).expect("made");
    let d = top.join("d");
    linked("sub/deep", &d);
    written(&top.join("input.rs"), b"", built(0));
    let side = top.with_file_name("side");
    fs::create_dir(&side).expect("made");
    let through = "d/../../../side/../top/input.rs";
    assert_eq!(answer(&top, &top, through), "fresh");
    fs::remove_dir(&side).expect("removed");
    assert_eq!(answer(&top, &top, through), "stale");
    fs::remove_file(top.join("input.rs")).expect("removed");
    assert_eq!(answer(&top, &top, through), "stale");
    assert_eq!(answer(&top, &top, "d/../../../gone/input.rs"), "fresh");
    written(&top.join("input.rs"), b"", built(0));
    linked("../../outside/gone", &top.join("far"));
    assert_eq!(answer(&top, &top, "d/../../../top/far/x.rs"), "stale");
    fs::create_dir(top.join("under")).expect("made");
    linked(top.join("under/../input.rs"), &top.with_file_name("ext"));
    assert_eq!(answer(&top, &top, "../ext"), "fresh");
    fs::remove_dir(top.join("under")).expect("removed");
    written(&top.join("under"), b"", built(0));
    assert_eq!(answer(&top, &top, "../ext"), "stale");
    assert_eq!(answer(&top, &top, "d/../../input.rs"), "fresh");
    written(&top.with_file_name("input.rs"), b"", built(0));
    fs::remove_file(&d).expect("removed");
    symlink("sub", &d).expect("linked");
    retimed(&d, built(1));
    assert_eq!(answer(&top, &top, "d/../../input.rs"), "stale");
    retimed(&d, built(0));
    assert_eq!(answer(&top, &top, "d/../../input.rs"), "fresh");
    fs::remove_file(&d).expect("removed");
    written(&d, b"", built(0));
    assert_eq!(answer(&top, &top, "d/../../input.rs"), "stale");
}

/// `fs::canonicalize` steps back over a `..` by the path's text, so it resolves a path whose
/// `..` stands behind a directory of mode 000, where the kernel refuses the path's status.
/// `d/../../input.rs`, with `d` such a directory, resolves to an old file above the top: the
/// record is stale, and fresh once `d` has mode 755. `e` is a link to `sub/deep`, and
/// `e/../../../side/closed/../../top/jump/f` passes `closed`, a directory of mode 000 beside
/// the top, then `jump`, a link of the top to a directory outside it: the record is stale with
/// `jump` as old as the record and with `jump` newer. With `closed` at mode 755 the record is
/// stale while `jump` is newer and fresh once `jump` is as old as the record. The test checks
/// mode 000 results only if `fs::metadata` fails for both paths.
#[test]
fn a_path_whose_status_the_kernel_refuses_is_placed_by_its_listed_spelling() {
    let (_scratch, top) = checkout("built-refused", &["a.rs"]);
    let base = top.parent().expect("the top stands in a directory");
    written(&base.join("input.rs"), b"", built(0));
    written(&base.join("outside/f"), b"", built(0));
    fs::create_dir_all(top.join("sub/deep")).expect("made");
    let (d, closed) = (top.join("d"), base.join("side/closed"));
    fs::create_dir(&d).expect("made");
    fs::create_dir_all(&closed).expect("made");
    linked("sub/deep", &top.join("e"));
    linked("../outside", &top.join("jump"));
    let (above, through) = (
        "d/../../input.rs",
        "e/../../../side/closed/../../top/jump/f",
    );
    let moded = |mode: u32| {
        for directory in [&d, &closed] {
            fs::set_permissions(directory, fs::Permissions::from_mode(mode)).expect("moded");
        }
    };
    moded(0o000);
    let refused = [above, through].map(|listed| fs::metadata(top.join(listed)).is_err());
    let resolved = [above, through].map(|listed| fs::canonicalize(top.join(listed)).ok());
    let old = [above, through].map(|listed| answer(&top, &top, listed));
    retimed(&top.join("jump"), built(1));
    let newer = answer(&top, &top, through);
    moded(0o755);
    if refused == [true, true] {
        let beside = fs::canonicalize(base).expect("the base's place");
        assert_eq!(resolved[0], Some(beside.join("input.rs")));
        assert_eq!(resolved[1], Some(beside.join("outside/f")));
        assert_eq!((old, newer), (["stale", "stale"], "stale"));
    }
    assert_eq!(answer(&top, &top, above), "fresh");
    assert_eq!(answer(&top, &top, through), "stale");
    retimed(&top.join("jump"), built(0));
    assert_eq!(answer(&top, &top, through), "fresh");
}

/// The record is stale where a link that an inspected path passes has a later modification
/// time of its own than the record: the path's last component, a directory of the path, a link
/// inside another link's target, a link behind another link's absolute target and a link of a
/// path spelled outside the crate's sources. A
/// link as old as the record leaves the record fresh, and the record lists the file the link
/// leads to. A link made under another name at the record's time and renamed into place keeps
/// that time, so the record stays fresh and lists the new target. A link with a later time
/// that lies outside the top, on a path that ends outside the top, leaves the record fresh.
#[test]
fn a_link_an_inspected_path_passes_is_held_by_its_own_time() {
    let (scratch, top) = checkout("built-links", &["b.rs", "live/leaf.rs", "only/tested.rs"]);
    let sources = top.join(SOURCES);
    let [b, leaf, tested] =
        ["b.rs", "live/leaf.rs", "only/tested.rs"].map(|name| format!("{SOURCES}/{name}"));
    let read = |listed: &str| {
        let path = record(&top, &[&b, &listed.replace("SOURCES", SOURCES)]);
        let read = Record::read(&top, &path).expect("the record reads");
        let line = read.line().to_string();
        let fresh = line == path.to_str().expect("UTF-8");
        assert_eq!(read.lists(&b), fresh, "{listed}: {line}");
        (fresh, read.lists(&leaf), read.lists(&tested))
    };
    let (fresh, stale) = ((true, true, false), (false, false, false));
    linked("live/leaf.rs", &sources.join("alias.rs"));
    linked("live", &sources.join("dir"));
    linked("live/leaf.rs", &sources.join("inner.rs"));
    linked("inner.rs", &sources.join("outer.rs"));
    linked(sources.join("live/leaf.rs"), &top.join("side.rs"));
    let placed = fs::canonicalize(&sources).expect("the sources' place");
    linked(placed.join("inner.rs"), &sources.join("whole.rs"));
    let rows = [
        ("SOURCES/alias.rs", sources.join("alias.rs")),
        ("SOURCES/dir/leaf.rs", sources.join("dir")),
        ("SOURCES/outer.rs", sources.join("inner.rs")),
        ("SOURCES/whole.rs", sources.join("inner.rs")),
        ("side.rs", top.join("side.rs")),
    ];
    for (listed, link) in &rows {
        assert_eq!(read(listed), fresh, "{listed}");
        retimed(link, built(0) + Duration::from_secs(1));
        assert_eq!(read(listed), stale, "{listed}");
        retimed(link, built(0));
    }
    let alias = sources.join("alias.rs");
    fs::remove_file(&alias).expect("removed");
    symlink("only/tested.rs", &alias).expect("linked");
    retimed(&alias, built(1));
    assert_eq!(read("SOURCES/alias.rs"), stale);
    linked("only/tested.rs", &sources.join("staged"));
    fs::rename(sources.join("staged"), &alias).expect("renamed");
    assert_eq!(read("SOURCES/alias.rs"), (true, false, true));
    written(&scratch.0.join("outside/out.rs"), b"", built(0));
    let late = scratch.0.join("outside/late.rs");
    symlink("out.rs", &late).expect("linked");
    retimed(&late, built(1));
    assert_eq!(read("../../outside/late.rs"), (true, false, false));
}

/// `fs::canonicalize` fails for `top/missing/..`, while `fs::metadata` succeeds for the listed
/// source's absolute path. The record reads stale against that top and names the source, and it
/// lists the source against the top's own path.
#[test]
fn a_top_that_cannot_be_canonicalized_makes_the_record_stale() {
    let (_scratch, top) = checkout("built-lost", &["a.rs"]);
    let a = format!("{SOURCES}/a.rs");
    let absolute = top.join(&a);
    let path = record(&top, &[&spelled(&absolute)]);
    let read = Record::read(&top, &path).expect("the record reads");
    assert!(read.lists(&a));
    let lost = top.join("missing/..");
    assert!(fs::canonicalize(&lost).is_err() && fs::metadata(&absolute).is_ok());
    let read = Record::read(&lost, &path).expect("the record reads");
    let line = read.line().to_string();
    let named = format!("since {} is newer", absolute.display());
    assert!(!read.lists(&a) && line.contains(&named), "{line}");
}

/// Each `refused` row pairs a path with the prefix where the kernel fails to read metadata,
/// resolve a link's target or follow a 41st link; `walked` stops at that prefix, and
/// `fs::metadata` fails for the path. `walked` runs to the end of each
/// path of `whole`, which the kernel resolves, and of `input.rs/`, which the kernel rejects
/// because `input.rs` is a file. Resolving a relative path through `alias` follows a link to
/// the top, which the kernel counts among the links it follows: a chain of 40 links has a
/// successful `fs::metadata` lookup from the top, while lookup through `alias` fails on link
/// 41. For a record older than the links, only a link inside the top counts as held.
#[cfg(target_os = "linux")]
#[test]
fn the_walk_stops_at_the_prefix_the_kernel_refuses() {
    use super::walked;
    let (scratch, top) = checkout("built-walk", &["a.rs"]);
    let top = fs::canonicalize(top).expect("the top's place");
    let later = SystemTime::UNIX_EPOCH + Duration::from_secs(u64::from(u32::MAX));
    fs::create_dir_all(top.join("sub/deep")).expect("made");
    written(&top.join("input.rs"), b"", built(0));
    written(&top.join(OsStr::from_bytes(b"\xff.rs")), b"", built(0));
    written(&top.join("closed/x.rs"), b"", built(0));
    let links = [
        ("d", "sub/deep".into()),
        ("loop", "loop".into()),
        ("dangling", "nowhere".into()),
        ("whole", top.join("sub")),
        ("sub/deep/up", "../../input.rs".into()),
        ("unnamed", PathBuf::from(OsStr::from_bytes(b"\xff.rs"))),
        ("l0", "input.rs".into()),
    ];
    for (link, target) in links {
        linked(target, &top.join(link));
    }
    for at in 1..=40 {
        linked(format!("l{}", at - 1), &top.join(format!("l{at}")));
    }
    let alias = scratch.0.join("alias");
    linked(&top, &alias);
    let rooted = Path::new("/..").join(top.strip_prefix("/").expect("an absolute top"));
    let rooted = rooted.join("d/../../input.rs");
    let whole = [
        Path::new("d/../../input.rs"),
        Path::new("d/../.."),
        Path::new("sub/../input.rs"),
        Path::new("l38"),
        Path::new("sub/deep/"),
        Path::new("./sub/./deep"),
        Path::new("sub//deep"),
        Path::new("whole/deep/../../input.rs"),
        Path::new("sub/deep/up"),
        Path::new("unnamed"),
        rooted.as_path(),
    ];
    for listed in whole {
        let walk = walked(&alias, listed, &top, later);
        let ran = walk.rest.is_none() && !walk.stale && !walk.held;
        assert!(ran, "{}: {:?}", listed.display(), walk.spelled);
        assert!(fs::canonicalize(alias.join(listed)).is_ok(), "{listed:?}");
    }
    let chain = walked(&top, Path::new("l39"), &top, later);
    assert!(chain.rest.is_none() && fs::metadata(top.join("l39")).is_ok());
    let chain = walked(&alias, Path::new("l39"), &top, later);
    assert!(chain.rest.is_none() && fs::metadata(alias.join("l39")).is_err());
    let earlier = built(0) - Duration::from_secs(60);
    let inner = walked(&top, Path::new("d"), &top, earlier);
    let outer = walked(Path::new("/"), &alias.join("input.rs"), &top, earlier);
    assert_eq!((inner.stale, inner.held), (true, true));
    assert_eq!((outer.stale, outer.held), (true, false));
    fs::set_permissions(top.join("closed"), fs::Permissions::from_mode(0o000)).expect("closed");
    let closed = fs::metadata(top.join("closed/x.rs")).is_err();
    let long = "n".repeat(256);
    let name = walked(&top, Path::new(&long), &top, later);
    assert!(name.rest.is_some() && !name.overlong);
    let refused = [
        ("d/../../gone.rs", Some("sub/deep/../../gone.rs")),
        ("gone/input.rs", Some("gone")),
        ("gone/../input.rs", Some("gone")),
        ("input.rs/x", Some("input.rs/x")),
        ("input.rs/..", Some("input.rs/..")),
        ("loop", Some("loop")),
        ("dangling", Some("nowhere")),
        (long.as_str(), Some(long.as_str())),
        ("closed/x.rs", closed.then_some("closed/x.rs")),
        ("closed/..", closed.then_some("closed/..")),
        ("l40", Some("l0")),
        ("input.rs/", None),
    ];
    let answers = refused.map(|(listed, _)| {
        let walk = walked(&top, Path::new(listed), &top, later);
        (
            walk.rest.is_some().then_some(walk.spelled),
            walk.stale,
            fs::metadata(top.join(listed)).is_ok(),
        )
    });
    fs::set_permissions(top.join("closed"), fs::Permissions::from_mode(0o700)).expect("opened");
    for ((listed, stop), (stopped, stale, status)) in refused.into_iter().zip(answers) {
        assert_eq!(stopped, stop.map(|stop| top.join(stop)), "{listed}");
        assert_eq!(stale, stop.is_some(), "{listed}");
        assert_eq!(status, stop.is_none() && listed != "input.rs/", "{listed}");
    }
    let side = top.with_file_name("side");
    fs::create_dir_all(side.join("deleted")).expect("made");
    let held = fs::File::open(side.join("deleted")).expect("opens");
    fs::remove_dir(side.join("deleted")).expect("removed");
    let number = std::os::fd::AsRawFd::as_raw_fd(&held);
    linked(format!("/proc/self/fd/{number}"), &side.join("hold"));
    linked("../top", &side.join("bridge"));
    for later in [1, 0] {
        written(&top.join("new.rs"), b"", built(later));
        let listed = "../side/hold/../bridge/new.rs";
        assert!(
            fs::metadata(top.join(listed)).is_ok() && fs::canonicalize(top.join(listed)).is_err()
        );
        assert_eq!(answer(&top, &top, listed), "stale");
    }
}

#[test]
fn the_help_gives_the_bound_on_a_record_its_constant() {
    let help = include_str!("../tools/weaken_orderings/help.md");
    let folded = help.split_whitespace().collect::<Vec<_>>().join(" ");
    let bound = format!("requires a regular file of at most {BOUND} bytes");
    assert!(folded.contains(&bound), "{bound}");
}
