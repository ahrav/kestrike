use std::ffi::{CString, OsStr};
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::{BOUND, Record, Refusal, walked};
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
        tv_nsec: since.subsec_nanos().into(),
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
    } else {
        println!("this process searches a directory of mode 000: the row is skipped");
    }
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o700)).expect("opened");
    let unnamed = top.join(SOURCES).join(OsStr::from_bytes(b"\xff.rs"));
    written(&unnamed, b"", built(1));
    symlink(&unnamed, top.join(SOURCES).join("alias.rs")).expect("linked");
    let alias = format!("{SOURCES}/alias.rs");
    let path = record(&top, &[&a, &alias, &b]);
    let read = Record::read(&top, &path).expect("the record reads");
    assert_eq!(read.line().to_string(), stale(&alias));
    let path = record(&top, &[&a, &gone, &c]);
    let read = Record::read(&top, &path).expect("the record reads");
    assert_eq!(read.line().to_string(), stale(&gone));
    assert!(!read.lists(&a));
    symlink(&unnamed, top.join("side.rs")).expect("linked");
    written(&top.join("Cargo.toml"), b"", built(1));
    let above = format!("{SOURCES}/../../../Cargo.toml");
    for listed in [alias.as_str(), "side.rs", above.as_str()] {
        let path = record(&top, &[listed]);
        let read = Record::read(&top, &path).expect("the record reads");
        assert_eq!(read.line().to_string(), stale(listed));
    }
}

/// For a listed path spelled outside the crate's source directory, `Record::read` skips the path
/// if its lexical normal form, joined to the top, lies outside the top: a missing file there
/// leaves the record fresh. `Record::read` checks each remaining path's status using its listed
/// spelling, and the record's line names the listed path where that status fails: a missing
/// file, a link loop, a chain of 5 or of 60 links to a name past the system's length limit, and
/// a `..` behind a removed link. A link to a file outside the checkout keeps the record fresh
/// until that file is newer than the record.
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
    symlink("loop.rs", top.join("loop.rs")).expect("linked");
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
    written(&outside, b"", built(1));
    assert_eq!(line("cache/payload"), stale("cache/payload"));
}

/// `d` is a link to `sub/deep`, so the listed path `d/../../input.rs` leaves the top by its text
/// and is the top's `input.rs` by its walk: the record is fresh while that file is as old as the
/// record and stale once the file is newer, is removed or lies in a missing directory. The same
/// spellings with one more `..` end outside the top, where a missing and a newer file leave the
/// record fresh. A top given through a link whose own time is later than the record's gives the
/// same result for a relative path and an absolute path spelled under that top. An absolute path
/// spelled through that link and read against the top's own path makes the record stale.
#[test]
fn a_path_whose_text_leaves_the_top_is_read_where_its_walk_ends() {
    let (scratch, top) = checkout("built-placed", &["a.rs"]);
    let a = format!("{SOURCES}/a.rs");
    fs::create_dir_all(top.join("sub/deep")).expect("made");
    linked("sub/deep", &top.join("d"));
    let alias = scratch.0.join("alias");
    symlink(&top, &alias).expect("linked");
    let line = |root: &Path, listed: &str| {
        let path = record(&top, &[&a, listed]);
        let read = Record::read(root, &path).expect("the record reads");
        let line = read.line().to_string();
        let fresh = line == path.to_str().expect("UTF-8");
        let used = if fresh { "fresh" } else { "stale" };
        let named = line.contains(&format!("since {} is newer", listed.replace("\\ ", " ")));
        assert!(
            read.lists(&a) == fresh && named != fresh,
            "{listed}: {line}"
        );
        used
    };
    let under = |root: &Path| format!("{}/d/../../input.rs", spelled(root));
    let rows = [
        (top.as_path(), "d/../../input.rs".to_owned()),
        (top.as_path(), under(&top)),
        (alias.as_path(), "d/../../input.rs".to_owned()),
        (alias.as_path(), under(&alias)),
    ];
    for (root, listed) in &rows {
        written(&top.join("input.rs"), b"", built(0));
        assert_eq!(line(root, listed), "fresh", "{listed}");
        written(&top.join("input.rs"), b"", built(1));
        assert_eq!(line(root, listed), "stale", "{listed}");
        fs::remove_file(top.join("input.rs")).expect("removed");
        assert_eq!(line(root, listed), "stale", "{listed}");
    }
    written(&top.join("input.rs"), b"", built(0));
    assert_eq!(line(&top, &under(&alias)), "stale");
    assert_eq!(line(&top, "d/../../gone/input.rs"), "stale");
    assert_eq!(line(&top, "d/../../../gone/input.rs"), "fresh");
    written(&top.with_file_name("input.rs"), b"", built(1));
    assert_eq!(line(&top, "d/../../../input.rs"), "fresh");
}

/// The record is stale where a link that an inspected path passes has a later modification
/// time of its own than the record: the path's last component, a directory of the path, a link
/// inside another link's target and a link of a path spelled outside the crate's sources. A
/// link as old as the record leaves the record fresh, and the record lists the file the link
/// leads to. A link made under another name at the record's time and renamed into place keeps
/// that time, so the record stays fresh and lists the new target. A newer link of a path that
/// ends outside the top leaves the record fresh.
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
    let rows = [
        ("SOURCES/alias.rs", sources.join("alias.rs")),
        ("SOURCES/dir/leaf.rs", sources.join("dir")),
        ("SOURCES/outer.rs", sources.join("inner.rs")),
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
    assert_eq!(read("SOURCES/alias.rs"), stale);
    linked("only/tested.rs", &sources.join("staged"));
    fs::rename(sources.join("staged"), &alias).expect("renamed");
    assert_eq!(read("SOURCES/alias.rs"), (true, false, true));
    written(&scratch.0.join("outside/out.rs"), b"", built(0));
    symlink("out.rs", scratch.0.join("outside/late.rs")).expect("linked");
    assert_eq!(read("../../outside/late.rs"), (true, false, false));
}

/// For each path the kernel places, `walked` ends at the place `fs::canonicalize` gives, with
/// `differs` and `stale` unset. For each path the kernel gives no place, `walked` stops, or the
/// status of the path as listed fails. The record's time stands in the year 2106, so each link's
/// own time is earlier. Relative paths in `placed` start at `alias`, a link to the top, which
/// the kernel counts among the links it follows: a chain of 39 links is placed through it, and
/// the kernel resolves a 40-link chain from `top`, but status lookup through `alias` fails. A
/// call whose `at` resolves to a different entry than the endpoint of the `listed` walk sets
/// `differs` and `stale`.
#[test]
fn the_walk_ends_where_the_kernel_places_a_path() {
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
        symlink(target, top.join(link)).expect("linked");
    }
    for at in 1..=40 {
        symlink(format!("l{}", at - 1), top.join(format!("l{at}"))).expect("linked");
    }
    let alias = scratch.0.join("alias");
    symlink(&top, &alias).expect("linked");
    let long = "n".repeat(256);
    let rooted = format!("/..{}/d/../../input.rs", top.display());
    let placed = [
        "d/../../input.rs",
        "d/../..",
        "sub/../input.rs",
        "l38",
        "sub/deep/",
        "./sub/./deep",
        "sub//deep",
        "whole/deep/../../input.rs",
        "sub/deep/up",
        "unnamed",
        rooted.as_str(),
    ];
    for listed in placed {
        let at = alias.join(listed);
        let walk = walked(&top, Path::new(listed), &at, later);
        let kernel = fs::canonicalize(&at).expect("the kernel places the path");
        assert_eq!(walk.place, kernel, "{listed}");
        assert!(!walk.differs && !walk.stale, "{listed}");
    }
    let chain = walked(&top, Path::new("l39"), &top.join("l39"), later);
    assert_eq!((chain.place, chain.stale), (top.join("input.rs"), false));
    let chain = walked(&top, Path::new("l39"), &alias.join("l39"), later);
    assert!(!chain.stale && fs::metadata(alias.join("l39")).is_err());
    let elsewhere = top.join("sub/../closed/x.rs");
    let other = walked(&top, Path::new("sub/../input.rs"), &elsewhere, later);
    assert_eq!((other.differs, other.stale), (true, true));
    fs::set_permissions(top.join("closed"), fs::Permissions::from_mode(0o000)).expect("closed");
    let searched = fs::metadata(top.join("closed/x.rs")).is_ok();
    let unplaced = [
        ("d/../../gone.rs", true),
        ("gone/input.rs", true),
        ("gone/../input.rs", true),
        ("input.rs/x", true),
        ("loop", true),
        ("dangling", true),
        (long.as_str(), true),
        ("closed/x.rs", !searched),
        ("l40", true),
        ("input.rs/", false),
        ("input.rs/..", false),
    ];
    for (listed, stops) in unplaced {
        let at = top.join(listed);
        let walk = walked(&top, Path::new(listed), &at, later);
        let kernel = fs::canonicalize(&at);
        assert_eq!(
            kernel.is_err(),
            listed != "closed/x.rs" || !searched,
            "{listed}"
        );
        assert_eq!((walk.stale, walk.differs), (stops, false), "{listed}");
        assert_eq!(fs::metadata(&at).is_err(), kernel.is_err(), "{listed}");
    }
    fs::set_permissions(top.join("closed"), fs::Permissions::from_mode(0o700)).expect("opened");
}

#[test]
fn the_help_gives_the_bound_on_a_record_its_constant() {
    let help = include_str!("../tools/weaken_orderings/help.md");
    let folded = help.split_whitespace().collect::<Vec<_>>().join(" ");
    let bound = format!("requires a regular file of at most {BOUND} bytes");
    assert!(folded.contains(&bound), "{bound}");
}
