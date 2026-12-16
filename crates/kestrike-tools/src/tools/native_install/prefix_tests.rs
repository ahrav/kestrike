use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Component, Path, PathBuf};

use super::{LISTED, empty, judged, resolved, resolved_by};
use crate::paths::tests::Scratch;
use crate::tools::json_field::document::Stop;

const OCCUPIED: &str = "is occupied; the controlled build installs into an empty PREFIX";
const NO_DIRECTORY: &str = "is no directory; the controlled build installs into an empty directory";
const LAST: &str = "names no entry and ends in an empty component, `.` or `..`; name the last \
                    component of an absent PREFIX by a plain name";

enum Answer {
    Resolves(&'static str),
    /// `Refused` matches the entire message after the escaped PREFIX and the separating space.
    Refused(String),
    /// `RefusedAhead` matches the start of that message, up to the text of an `io::Error`.
    RefusedAhead(String),
}

/// `Restricted` sets a directory's mode and restores mode 0700 on drop, so that a `Scratch`
/// declared ahead of it removes the tree after a failed row too.
struct Restricted<'a>(&'a Path);

impl<'a> Restricted<'a> {
    fn new(directory: &'a Path, mode: u32) -> Self {
        fs::set_permissions(directory, fs::Permissions::from_mode(mode)).unwrap();
        Self(directory)
    }
}

impl Drop for Restricted<'_> {
    fn drop(&mut self) {
        let _ = fs::set_permissions(self.0, fs::Permissions::from_mode(0o700));
    }
}

fn byte_refusal(named: &str, byte: &str) -> String {
    format!(
        "{named} holds the byte `{byte}`; the controlled build takes a PREFIX whose bytes, as \
         spelled and as resolved, stand in `{LISTED}`"
    )
}

fn in_list(path: &Path) -> bool {
    let bytes = path.as_os_str().as_bytes();
    bytes.iter().all(|byte| LISTED.as_bytes().contains(byte))
}

/// Under a `root` whose own path holds a byte outside [`LISTED`], `resolved` refuses every
/// PREFIX for that byte, and `judge` asserts that refusal in place of `answer`.
#[track_caller]
fn judge(root: &Path, name: &str, answer: &Answer) {
    let got = resolved(root.join(name).as_os_str());
    answered(root, name, got, answer);
}

#[track_caller]
fn answered(root: &Path, name: &str, got: Result<PathBuf, String>, answer: &Answer) {
    let prefix = root.join(name);
    let shown = prefix.as_os_str().as_bytes().escape_ascii().to_string();
    if !in_list(root) {
        let reason = got.expect_err("a PREFIX under a root outside the byte list is refused");
        let tail = format!("stand in `{LISTED}`");
        assert!(
            reason.starts_with(&shown) && reason.ends_with(&tail),
            "the scratch root {} holds a byte outside the list, so {name:?} is refused for \
             that byte: {reason}",
            root.display()
        );
        return;
    }
    match answer {
        Answer::Resolves(to) => assert_eq!(got, Ok(root.join(to)), "{name:?}"),
        Answer::Refused(tail) => assert_eq!(got, Err(format!("{shown} {tail}")), "{name:?}"),
        Answer::RefusedAhead(head) => {
            let reason = got.expect_err("the PREFIX is refused");
            let head = format!("{shown} {head}");
            assert!(reason.starts_with(&head), "{name:?}: {reason}");
        }
    }
}

fn fixture(root: &Path) {
    fs::create_dir(root.join("empty")).unwrap();
    symlink("empty", root.join("link-to-empty")).unwrap();
    fs::create_dir(root.join("hidden-entry")).unwrap();
    fs::write(root.join("hidden-entry/.keep"), "").unwrap();
    fs::create_dir(root.join("line-feed-name")).unwrap();
    fs::write(root.join("line-feed-name").join("\n"), "").unwrap();
    fs::create_dir_all(root.join("occupied/lib")).unwrap();
    fs::write(root.join("occupied/lib/librte_net_stale.a"), "!<arch>\n").unwrap();
    fs::write(root.join("file"), "").unwrap();
    symlink("nowhere", root.join("link-to-nothing")).unwrap();
    symlink("link-to-itself", root.join("link-to-itself")).unwrap();
    for (at, name) in ["a$b", "a#b", "a&b", "a\\b", "a b"].iter().enumerate() {
        fs::create_dir(root.join(name)).unwrap();
        symlink(name, root.join(format!("link-{at}"))).unwrap();
    }
}

#[test]
fn a_prefix_resolves_where_it_is_an_empty_directory_or_an_absent_plain_name_under_one() {
    let scratch = Scratch::new("prefix-accepted");
    let root = &scratch.0;
    fixture(root);
    for (name, to) in [
        ("absent", "absent"),
        ("...", "..."),
        ("empty", "empty"),
        ("link-to-empty", "empty"),
        ("empty/", "empty"),
        ("empty/.", "empty"),
        ("empty//.", "empty"),
        ("hidden-entry/../empty", "empty"),
        ("empty/./absent", "empty/absent"),
        ("empty//absent", "empty/absent"),
        ("empty/../absent", "absent"),
        ("link-to-empty/absent", "empty/absent"),
        (
            "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789._+-",
            "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789._+-",
        ),
    ] {
        judge(root, name, &Answer::Resolves(to));
    }
    assert!(fs::read_dir(root.join("empty")).unwrap().next().is_none());
    assert!(!root.join("absent").exists());
}

#[test]
fn a_prefix_is_refused_where_it_is_occupied_no_directory_or_under_no_resolving_parent() {
    let scratch = Scratch::new("prefix-refused");
    let root = &scratch.0;
    fixture(root);
    let shown = root.display();
    let ahead = |head: &str| Answer::RefusedAhead(head.to_owned());
    let whole = |tail: &str| Answer::Refused(tail.to_owned());
    let long = "n".repeat(256);
    let over_the_path_limit = format!("empty{}", "/.".repeat(2048));
    let not_a_directory = io::Error::from_raw_os_error(libc::ENOTDIR);
    let too_long = io::Error::from_raw_os_error(libc::ENAMETOOLONG);
    for (name, answer) in [
        ("hidden-entry", whole(OCCUPIED)),
        ("line-feed-name", whole(OCCUPIED)),
        ("occupied", whole(OCCUPIED)),
        ("file", whole(NO_DIRECTORY)),
        ("absent/", whole(LAST)),
        ("absent/.", whole(LAST)),
        ("absent/..", whole(LAST)),
        (
            "link-to-nothing",
            ahead("names an entry that resolves to none: "),
        ),
        ("link-to-itself", ahead("cannot be resolved: ")),
        ("link-to-itself/under", ahead("cannot be resolved: ")),
        ("file/under", ahead("cannot be resolved: ")),
        (
            "file/../empty",
            whole(&format!("cannot be resolved: {not_a_directory}")),
        ),
        (long.as_str(), ahead("cannot be resolved: ")),
        (
            over_the_path_limit.as_str(),
            whole(&format!("cannot be resolved: {too_long}")),
        ),
        (
            "absent-parent/under",
            ahead(&format!(
                "names no entry, and its parent {shown}/absent-parent cannot be resolved: "
            )),
        ),
        (
            "absent/../hidden-entry",
            ahead(&format!(
                "names no entry, and its parent {shown}/absent/.. cannot be resolved: "
            )),
        ),
    ] {
        judge(root, name, &answer);
    }
    if in_list(root) {
        let reason = resolved(root.join("occupied/.").as_os_str()).unwrap_err();
        assert_eq!(reason, format!("{shown}/occupied {OCCUPIED}"));
    }
    for (at, (byte, escaped)) in [
        ("$", "$"),
        ("#", "#"),
        ("&", "&"),
        ("\\", r"\\"),
        (" ", " "),
    ]
    .iter()
    .enumerate()
    {
        let target = format!("{shown}/a{escaped}b");
        let tail = byte_refusal(&format!("resolves to {target}, which"), escaped);
        judge(root, &format!("link-{at}"), &Answer::Refused(tail));
        let tail = byte_refusal(&format!("resolves to {target}/absent, which"), escaped);
        judge(root, &format!("link-{at}/absent"), &Answer::Refused(tail));
        let directory = root.join(format!("a{byte}b"));
        assert!(fs::read_dir(directory).unwrap().next().is_none(), "{byte}");
    }
}

/// `lexical` models canonicalization based solely on path components.
#[expect(
    clippy::unnecessary_wraps,
    reason = "the stand-in has the signature of `fs::canonicalize`"
)]
fn lexical(path: &Path) -> io::Result<PathBuf> {
    let mut resolved = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                resolved.pop();
            }
            Component::CurDir => {}
            other => resolved.push(other),
        }
    }
    Ok(resolved)
}

#[test]
fn a_prefix_through_a_file_is_refused_by_its_lookup_where_the_resolver_drops_the_file() {
    let scratch = Scratch::new("prefix-lookup");
    let root = &scratch.0;
    fixture(root);
    assert_eq!(
        lexical(&root.join("file/../empty")).unwrap(),
        root.join("empty")
    );
    let not_a_directory = io::Error::from_raw_os_error(libc::ENOTDIR);
    // The unchanged link name distinguishes `lexical` from `fs::canonicalize`.
    for (name, answer) in [
        ("link-to-empty", Answer::Resolves("link-to-empty")),
        ("hidden-entry/../empty", Answer::Resolves("empty")),
        (
            "file/../empty",
            Answer::Refused(format!("cannot be resolved: {not_a_directory}")),
        ),
    ] {
        let got = resolved_by(root.join(name).as_os_str(), lexical);
        answered(root, name, got, &answer);
    }
}

#[test]
fn a_prefix_is_refused_at_its_first_byte_outside_the_list_and_where_it_is_relative() {
    assert_eq!(
        LISTED,
        "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789/._+-"
    );
    for relative in ["opt/spdk", "", "./opt", "~/opt", "opt$"] {
        let reason = resolved(relative.as_ref()).unwrap_err();
        let expected = format!("{relative} is relative; name an absolute path");
        assert_eq!(reason, expected);
    }
    for (byte, escaped) in [
        (b'$', "$"),
        (b'\\', r"\\"),
        (b'&', "&"),
        (b'#', "#"),
        (b' ', " "),
        (b'\n', r"\n"),
        (b'\t', r"\t"),
        (b'\'', r"\'"),
        (b'"', "\\\""),
        (b':', ":"),
        (b'~', "~"),
        (b'=', "="),
        (b'@', "@"),
        (b',', ","),
        (b'*', "*"),
        (b'`', "`"),
        (0xc3, r"\xc3"),
        (0xff, r"\xff"),
        (0x00, r"\x00"),
    ] {
        let prefix = OsString::from_vec([&b"/opt/a"[..], &[byte], b"c$"].concat());
        let named = format!("/opt/a{escaped}c$");
        let reason = resolved(&prefix).unwrap_err();
        assert_eq!(reason, byte_refusal(&named, escaped));
    }
    for byte in 0..=u8::MAX {
        let prefix = OsString::from_vec(vec![b'/', b'x', byte, b'y']);
        let refused = match resolved(&prefix) {
            Ok(_) => false,
            Err(reason) => reason.contains(" holds the byte `"),
        };
        let outside = !LISTED.as_bytes().contains(&byte);
        assert_eq!(refused, outside, "the byte {byte:#04x}");
    }
}

#[test]
fn an_absent_prefix_under_the_root_directory_has_the_root_directory_as_its_parent() {
    let prefix = "/kestrike-native-install-absent-prefix";
    let unwritable = format!(
        "{prefix} names no entry, and its parent / is no directory this user can search and write"
    );
    match resolved(prefix.as_ref()) {
        Ok(path) => {
            assert_eq!(path, Path::new(prefix));
            assert!(
                fs::read_dir("/root").is_ok(),
                "a user that cannot list /root writes the root directory"
            );
        }
        Err(reason) => assert_eq!(reason, unwritable),
    }
}

#[test]
fn a_listing_that_fails_at_its_open_or_at_its_first_read_is_refused() {
    type Entries = std::vec::IntoIter<io::Result<()>>;
    let failed = || io::Error::from_raw_os_error(libc::EIO);
    let listings: [io::Result<Entries>; 2] = [Err(failed()), Ok(vec![Err(failed())].into_iter())];
    for listing in listings {
        let reason = empty("/p", listing).unwrap_err();
        assert!(reason.starts_with("/p cannot be listed: "), "{reason}");
        let tail = "installs into a PREFIX it lists as empty";
        assert!(reason.ends_with(tail), "{reason}");
    }
    let none: io::Result<Entries> = Ok(Vec::new().into_iter());
    assert_eq!(empty("/p", none), Ok(()));
    let one: io::Result<Entries> = Ok(vec![Ok(()), Err(failed())].into_iter());
    assert_eq!(empty("/p", one), Err(format!("/p {OCCUPIED}")));
    let file: io::Result<Entries> = Err(io::Error::from_raw_os_error(libc::ENOTDIR));
    assert_eq!(empty("/p", file), Err(format!("/p {NO_DIRECTORY}")));
}

#[test]
fn a_prefix_is_refused_where_the_user_cannot_list_search_or_write_it() {
    let scratch = Scratch::new("prefix-modes");
    let root = &scratch.0;
    for name in [
        "mode-0300/lib",
        "mode-0600",
        "mode-0500",
        "mode-0555",
        "empty",
    ] {
        fs::create_dir_all(root.join(name)).unwrap();
    }
    let archive = root.join("mode-0300/lib/librte_net_stale.a");
    fs::write(&archive, "!<arch>\n").unwrap();
    let directory = |name: &str| -> PathBuf { root.join(name) };
    let (closed, unsearched) = (directory("mode-0300"), directory("mode-0600"));
    let (unwritten, parent) = (directory("mode-0500"), directory("mode-0555"));
    {
        let _closed = Restricted::new(&closed, 0o300);
        let _unsearched = Restricted::new(&unsearched, 0o600);
        let _unwritten = Restricted::new(&unwritten, 0o500);
        let _parent = Restricted::new(&parent, 0o555);
        if fs::read_dir(&closed).is_ok() {
            eprintln!(
                "a_prefix_is_refused_where_the_user_cannot_list_search_or_write_it: this process \
                 lists a mode 0300 directory, as root does, so the modes bind nothing and the \
                 five rows are skipped"
            );
            return;
        }
        let shown = root.display();
        let unwritable = "is no directory this user can search and write";
        let permission_denied = io::Error::from_raw_os_error(libc::EACCES);
        let ahead = |head: &str| Answer::RefusedAhead(head.to_owned());
        for (name, answer) in [
            ("mode-0300", ahead("cannot be listed: ")),
            ("mode-0600/under", ahead("cannot be resolved: ")),
            (
                "mode-0600/../empty",
                Answer::Refused(format!("cannot be resolved: {permission_denied}")),
            ),
            (
                "mode-0500",
                Answer::Refused(format!(
                    "{unwritable}; the controlled build installs into it"
                )),
            ),
            (
                "mode-0555/absent",
                Answer::Refused(format!(
                    "names no entry, and its parent {shown}/mode-0555 {unwritable}"
                )),
            ),
        ] {
            judge(root, name, &answer);
        }
    }
    assert_eq!(fs::read_to_string(&archive).unwrap(), "!<arch>\n");
    for name in ["mode-0600", "mode-0500", "mode-0555", "empty"] {
        let mut entries = fs::read_dir(root.join(name)).unwrap();
        assert!(entries.next().is_none(), "{name}");
    }
}

#[test]
fn the_word_prints_the_resolved_path_and_a_line_feed_and_refuses_at_exit_1() {
    let scratch = Scratch::new("prefix-word");
    let root = &scratch.0;
    fs::create_dir(root.join("empty")).unwrap();
    fs::write(root.join("file"), "").unwrap();
    if !in_list(root) {
        eprintln!(
            "the_word_prints_the_resolved_path_and_a_line_feed_and_refuses_at_exit_1: the \
             scratch root {} holds a byte outside the list, which the rows of `resolved` cover",
            root.display()
        );
        return;
    }
    let spelled = root.join("empty/./absent");
    let printed = format!("{}/empty/absent\n", root.display());
    assert_eq!(judged(spelled.as_os_str()), Ok(printed));
    let file = root.join("file");
    let reason = format!("{} {NO_DIRECTORY}", file.display());
    assert_eq!(judged(file.as_os_str()), Err(Stop::refused(reason)));
}
