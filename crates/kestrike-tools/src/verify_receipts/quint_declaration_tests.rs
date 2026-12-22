//! [`QuintDeclaration`] reads its file at the first call and at no later one, through no link
//! below the checkout's top,
//! tells a declaration that is absent from one that stands and cannot be read, and writes a
//! repeated member's name so that it adds no line end to the crash and reads as no other name.
//! The first case changes what stands at the declaration's path behind the first call and asks
//! again; the others plant an entry that is no regular file, a link, a file in a directory's
//! place, or nothing, and repeat members whose names hold line ends, a backslash and characters
//! that stand as they are.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use rustix::fs::{CWD, FileType, Mode, mknodat};

use super::{QUINT_DECLARATION, QuintDeclaration};
use crate::json::{self, Text, Value};
use crate::paths::tests::Scratch;

/// A second call takes the first call's parse, whatever the file holds by then, and a
/// declaration that was absent at the first call stays absent once a file stands at its path.
/// A reader that opened the path at each call would return the second text, and one that kept
/// a parse but no failure would find the file that the absent declaration's checkout gained.
#[test]
fn a_second_call_takes_the_first_read_s_parse_or_its_failure() {
    let scratch = Scratch::new("verify-receipts-quint-declaration");
    let file = scratch.0.join(QUINT_DECLARATION);
    fs::create_dir_all(file.parent().expect("a directory")).expect("the directory is made");
    let absent = QuintDeclaration::new(&scratch.0);
    assert_eq!(absent.standing(), Ok(None));
    fs::write(&file, r#"{"tests": ["first"]}"#).expect("the declaration is written");
    assert_eq!(absent.standing(), Ok(None));
    let unread = absent
        .value()
        .expect_err("an absent declaration gives no value");
    let reason = unread.to_string();
    assert!(reason.starts_with("Crash: unreadable "), "{reason}");
    let read = QuintDeclaration::new(&scratch.0);
    let first = json::parse(r#"{"tests": ["first"]}"#).expect("a declaration");
    assert_eq!(read.value(), Ok(&first));
    fs::write(&file, r#"{"tests": ["second"]}"#).expect("the declaration is replaced");
    assert_eq!(read.standing(), Ok(Some(&first)));
    fs::remove_file(&file).expect("the declaration is removed");
    assert_eq!(read.value(), Ok::<&Value, _>(&first));
}

/// An entry at the path that is no regular file is a declaration that stands and cannot be
/// read, and no absent one: for a socket, for a FIFO and for a directory both calls return the
/// crash. The FIFO has no writer, and the read opens it for no data, so it does not wait for
/// one: the reads of the socket and of the FIFO each run on a thread of their own under a
/// bound of 30 seconds, so a read that waited for a writer would fail the case and hold no
/// run. A reader that took an entry it
/// cannot read for an absent file would hold no `blocked`
/// mapping of such a checkout to the lane's validation under an upload that lists the
/// directory of the shard runs.
#[test]
fn an_entry_that_is_no_regular_file_is_unreadable_and_not_absent() {
    let crash = Err("Crash: unreadable <path>: it is no regular file".to_owned());
    for kind in [FileType::Socket, FileType::Fifo] {
        let node = Scratch::new("verify-receipts-quint-declaration");
        let file = node.0.join(QUINT_DECLARATION);
        fs::create_dir_all(file.parent().expect("a directory")).expect("the directory is made");
        mknodat(CWD, &file, kind, Mode::from_raw_mode(0o600), 0).expect("a node at the path");
        let top = node.0.clone();
        let (sent, received) = std::sync::mpsc::channel();
        std::thread::spawn(move || sent.send(read(&top)).expect("the case waits for the read"));
        let ended = received
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("the read returns within 30 seconds");
        assert_eq!(ended, crash, "{kind:?}");
    }
    let held = Scratch::new("verify-receipts-quint-declaration");
    fs::create_dir_all(held.0.join(QUINT_DECLARATION)).expect("a directory at the path");
    assert_eq!(read(&held.0), crash);
}

/// `read` is what a new [`QuintDeclaration`] of the checkout at `top` says: whether a
/// declaration stands, or the crash with the declaration's path written `<path>`, in the
/// crash's head and, behind a system error, in the place of the path's `repr`. A value is
/// returned where a declaration stands and nowhere else, and where the read is a crash `value`
/// returns the same fault.
fn read(top: &Path) -> Result<bool, String> {
    let file = top.join(QUINT_DECLARATION);
    let declaration = QuintDeclaration::new(top);
    let standing = declaration.standing().map(|value| value.is_some());
    match (&standing, declaration.value()) {
        (Ok(stands), value) => assert_eq!(value.is_ok(), *stands),
        (Err(fault), value) => assert_eq!(value.err().as_ref(), Some(fault)),
    }
    standing.map_err(|fault| {
        let path = file.display().to_string();
        let opened = Text::from_os(super::spelled(&file).as_os_str());
        let quoted = crate::python::repr_3_9(&Value::String(opened));
        let said = fault.to_string().replace(&quoted, "'<path>'");
        said.replace(&path, "<path>")
    })
}

/// The read follows no link below the checkout's top. A link at the file, to a readable
/// declaration outside the checkout, to no entry or to itself, and a link at the file's
/// directory to a directory that holds a readable declaration, are each the crash that names
/// the link by its path below the top. A regular file where the directory stands is the crash
/// of the failed open. None of them is an absent declaration, which is a path with no entry
/// at the file or at its directory. A reader that followed a link would return the declaration
/// behind the first link and behind the directory's, and one that asked a status of the path
/// would take the two links that do not resolve and the file in the directory's place for an
/// absent declaration. The boundary is the checkout's top: a link at `verification`, the first
/// component below it, is refused by its name, and a link that names the top itself is
/// followed, so a reader that held only the file and its directory to the rule, or one that
/// refused a top named through a link, fails the case. On Linux a watch on the declaration
/// outside the checkout counts no open of it for data behind the links that lead to it, and a
/// watch on a declaration that stands counts one, so a reader that opened the path with its
/// links followed and named the link afterwards fails the case as well.
#[test]
fn a_link_at_a_component_is_unreadable_and_an_entry_that_is_absent_is_absent() {
    #[cfg(target_os = "linux")]
    use crate::control_text::roots_tests::{opens, watched};
    let declared = r#"{"tests": ["first"]}"#;
    let outside = Scratch::new("verify-receipts-quint-declaration-outside");
    fs::write(outside.0.join("expected.json"), declared).expect("a declaration outside");
    #[cfg(target_os = "linux")]
    let mut behind = watched(&outside.0.join("expected.json"));
    let checkout = || {
        let scratch = Scratch::new("verify-receipts-quint-declaration");
        fs::create_dir(scratch.0.join("verification")).expect("the directory is made");
        scratch
    };
    let folder = |scratch: &Scratch| scratch.0.join("verification/quint");
    let unreadable = |reason: &str| Err(format!("Crash: unreadable <path>: {reason}"));
    let leaf = "'verification/quint/expected.json' is a symbolic link";
    let targets = [
        outside.0.join("expected.json"),
        PathBuf::from("nowhere"),
        PathBuf::from("expected.json"),
    ];
    for target in targets {
        let scratch = checkout();
        fs::create_dir(folder(&scratch)).expect("the directory is made");
        symlink(&target, folder(&scratch).join("expected.json")).expect("a link at the file");
        assert_eq!(read(&scratch.0), unreadable(leaf), "{target:?}");
    }
    let scratch = checkout();
    symlink(&outside.0, folder(&scratch)).expect("a link at the directory");
    let linked = unreadable("'verification/quint' is a symbolic link");
    assert_eq!(read(&scratch.0), linked);
    let scratch = Scratch::new("verify-receipts-quint-declaration");
    fs::create_dir(outside.0.join("quint")).expect("the directory is made");
    fs::hard_link(
        outside.0.join("expected.json"),
        outside.0.join("quint/expected.json"),
    )
    .expect("the declaration outside stands under a second name");
    symlink(&outside.0, scratch.0.join("verification")).expect("a link at the first component");
    let first = unreadable("'verification' is a symbolic link");
    assert_eq!(read(&scratch.0), first);
    #[cfg(target_os = "linux")]
    assert_eq!(opens(&mut behind), 0, "the declaration behind the links");
    let scratch = checkout();
    fs::write(folder(&scratch), "a file\n").expect("a file at the directory");
    let through = unreadable("[Errno 20] Not a directory: '<path>'");
    assert_eq!(read(&scratch.0), through);
    let scratch = checkout();
    assert_eq!(read(&scratch.0), Ok(false));
    fs::create_dir(folder(&scratch)).expect("the directory is made");
    assert_eq!(read(&scratch.0), Ok(false));
    fs::write(folder(&scratch).join("expected.json"), declared).expect("a declaration");
    #[cfg(target_os = "linux")]
    let mut standing = watched(&folder(&scratch).join("expected.json"));
    assert_eq!(read(&scratch.0), Ok(true));
    #[cfg(target_os = "linux")]
    assert_eq!(opens(&mut standing), 1, "a declaration that stands");
    let alias = outside.0.join("alias");
    symlink(&scratch.0, &alias).expect("a link that names the top");
    assert_eq!(read(&alias), Ok(true));
}

/// Only the walk's own lookup that finds no entry is an absent declaration. A status call or a
/// reopen that fails with `ENOENT` on an entry the walk had found, a lookup that ends in
/// another error, a link and a refused name each stand and cannot be read, and the two walks
/// that end in `ENOENT` give the same crash. A rule that read every `ENOENT` of the walk as an
/// absent declaration would hold no `blocked` mapping of such a checkout to the lane's
/// validation under an upload that lists the directory of the shard runs.
#[test]
fn only_a_lookup_that_finds_no_entry_is_an_absent_declaration() {
    use std::io::Error;

    use super::super::walk::Unopened;
    use super::unwalked;
    let path = Path::new("/top/verification/quint/expected.json");
    let lookup = unwalked(
        path,
        Unopened::System(Error::from_raw_os_error(libc::ENOENT)),
    );
    assert!(lookup.absent);
    let standing = [
        Unopened::Status(Error::from_raw_os_error(libc::ENOENT)),
        Unopened::Reopened(Error::from_raw_os_error(libc::ENOENT)),
        Unopened::System(Error::from_raw_os_error(libc::ENOTDIR)),
        Unopened::System(Error::from_raw_os_error(libc::EACCES)),
        Unopened::Linked(PathBuf::from("verification")),
        Unopened::Unnamed,
    ];
    let read: Vec<_> = standing.map(|failed| unwalked(path, failed)).into();
    assert!(read.iter().all(|unparsed| !unparsed.absent));
    assert_eq!([&read[0].crash, &read[1].crash], [&lookup.crash; 2]);
}

/// The crash of a repeated member writes the member's name so that the name adds no line end
/// to the crash and two names never read alike. Each row is a name as the file spells it and
/// as the crash writes it. A line feed, a carriage return, an escape character, a delete, a
/// next line, a line separator, a paragraph separator and a right-to-left override are each an
/// escape: a writer that escaped the line feed alone, the ASCII controls alone or the control
/// characters alone would leave one of them as it is, and a reader of the crash that ends a
/// line there would read text of the file's own choosing as a line of standard error. A
/// backslash is doubled, so the name that holds a backslash and `n` is not written as the name
/// that holds a line feed is. A letter outside ASCII and a double quote stand as they are,
/// where a writer that escaped every character outside the plain ones would rewrite them. Each
/// row holds the whole fault, with the declaration's path as the fixture spells it.
#[test]
fn the_crash_of_a_repeated_member_writes_its_name_on_one_line_and_as_no_other_name() {
    let scratch = Scratch::new("verify-receipts-quint-declaration");
    let file = scratch.0.join(QUINT_DECLARATION);
    fs::create_dir_all(file.parent().expect("a directory")).expect("the directory is made");
    let names = [
        (r"a\nb", r"a\nb"),
        (r"a\\nb", r"a\\nb"),
        (r"a\rb", r"a\rb"),
        (r"a\u001bb", r"a\x1bb"),
        (r"a\u007fb", r"a\x7fb"),
        (r"a\u0085b", r"a\x85b"),
        (r"a\u2028b", r"a\u2028b"),
        (r"a\u2029b", r"a\u2029b"),
        (r"a\u202eb", r"a\u202eb"),
        ("\u{e9}\\\"", "\u{e9}\""),
    ];
    for (spelled, written) in names {
        let repeating = format!(r#"{{"tests": [], "{spelled}": 1, "{spelled}": 2}}"#);
        fs::write(&file, repeating).expect("the declaration is written");
        let read = QuintDeclaration::new(&scratch.0);
        let fault = read.value().expect_err("a repeated member gives no value");
        let crash = format!(
            "Crash: unreadable {}: repeated member {written}",
            file.display()
        );
        assert_eq!(fault.to_string(), crash, "{spelled}");
    }
}
