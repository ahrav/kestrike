use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink};
use std::path::{Component, Path, PathBuf};

use super::{
    Identity, LISTED, PER_PROCESS, Seen, empty, identity, judged, on_procfs, private, read,
    resolved, resolved_by,
};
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
    let got = resolved(root.join(name).as_os_str()).map(|admitted| admitted.path);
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

/// A new directory at mode 0755 whatever the umask: the rule refuses a directory that its group can write, which one made at the mode a umask of 002 leaves is.
fn admitted_dir(directory: &Path) {
    fs::DirBuilder::new().mode(0o755).create(directory).unwrap();
}

fn fixture(root: &Path) {
    admitted_dir(&root.join("empty"));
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
        let got = resolved_by(root.join(name).as_os_str(), lexical).map(|admitted| admitted.path);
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
        Ok(admitted) => {
            assert_eq!(admitted.path, Path::new(prefix));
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
fn an_occupied_listing_is_judged_by_its_first_entry_alone() {
    let mut taken = 0;
    let entries = (0..3).map(|_| {
        taken += 1;
        Ok::<(), io::Error>(())
    });
    assert_eq!(empty("/p", Ok(entries)), Err(format!("/p {OCCUPIED}")));
    assert_eq!(taken, 1);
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
    admitted_dir(&root.join("empty"));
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
    let numbers = |directory: &Path| {
        let found = fs::metadata(directory).unwrap();
        format!("{} {}", found.dev(), found.ino())
    };
    let printed = format!(
        "{}/empty/absent\nparent {}\n",
        root.display(),
        numbers(&root.join("empty"))
    );
    assert_eq!(judged(spelled.as_os_str()), Ok(printed));
    symlink("empty", root.join("link")).unwrap();
    let printed = format!(
        "{}/empty\ndirectory {}\n",
        root.display(),
        numbers(&root.join("empty"))
    );
    assert_eq!(judged(root.join("link").as_os_str()), Ok(printed));
    assert_ne!(numbers(&root.join("empty")), numbers(root));
    let file = root.join("file");
    let reason = format!("{} {NO_DIRECTORY}", file.display());
    assert_eq!(judged(file.as_os_str()), Err(Stop::refused(reason)));
}

#[test]
fn identity_prints_the_numbers_of_a_directory_and_of_a_link_to_it_as_the_second_line_holds_them() {
    let scratch = Scratch::new("prefix-identity");
    let root = &scratch.0;
    admitted_dir(&root.join("empty"));
    symlink("empty", root.join("link")).unwrap();
    let found = fs::metadata(root.join("empty")).unwrap();
    let numbers = format!("{} {}\n", found.dev(), found.ino());
    let above = fs::metadata(root).unwrap();
    assert_ne!((found.dev(), found.ino()), (above.dev(), above.ino()));
    for name in ["empty", "link", "empty/.", "link/../empty"] {
        let printed = identity(root.join(name).as_os_str());
        assert_eq!(printed, Ok(numbers.clone()), "{name}");
    }
    if in_list(root) {
        let answer = judged(root.join("link").as_os_str()).unwrap();
        let second = format!("directory {numbers}");
        assert_eq!(answer.split_once('\n').map(|lines| lines.1), Some(&*second));
    }
    let absent = root.join("absent");
    let reason = format!(
        "{} cannot be looked up: No such file or directory (os error 2)",
        absent.as_os_str().as_bytes().escape_ascii()
    );
    assert_eq!(identity(absent.as_os_str()), Err(Stop::refused(reason)));
}

/// Each process of a build resolves `/proc/self` and `/dev/fd` on its own, so one spelling under
/// them names one directory to the tool and another to `configure` or `make`.
#[test]
fn a_prefix_is_refused_where_its_walk_reaches_a_name_the_kernel_resolves_per_process() {
    let scratch = Scratch::new("prefix-per-process");
    let root = &scratch.0;
    admitted_dir(&root.join("empty"));
    if !in_list(root) {
        return;
    }
    let shown = root.display();
    symlink("/proc/self/root", root.join("link-to-view")).unwrap();
    symlink("link-to-view", root.join("link-to-link")).unwrap();
    symlink(
        format!("/dev/fd/../root{shown}/empty"),
        root.join("link-by-fd"),
    )
    .unwrap();
    let held = fs::File::open(root.join("empty")).unwrap();
    let descriptor = std::os::fd::AsRawFd::as_raw_fd(&held);
    let pid = std::process::id();
    assert_eq!(PER_PROCESS, ["/proc", "/dev/fd"]);
    for (spelled, through) in [
        (format!("/proc/self/root{shown}/empty"), "/proc"),
        (format!("/proc/self/root{shown}/absent"), "/proc"),
        (format!("/proc/{pid}/root{shown}/empty"), "/proc"),
        (format!("/proc/thread-self/root{shown}/empty"), "/proc"),
        (format!("/proc/self/fd/{descriptor}"), "/proc"),
        (format!("/proc/self/fd/{descriptor}/absent"), "/proc"),
        (format!("/dev/fd/{descriptor}"), "/dev/fd"),
        (format!("/dev/fd/{descriptor}/absent"), "/dev/fd"),
        (
            format!("{shown}/../../../../../../../../proc/self/root{shown}/empty"),
            "/proc",
        ),
        (format!("{shown}/link-to-view{shown}/empty"), "/proc"),
        (format!("{shown}/link-to-link{shown}/absent"), "/proc"),
        (format!("{shown}/link-by-fd"), "/dev/fd"),
    ] {
        let reason = resolved(spelled.as_ref()).expect_err(&spelled);
        let expected = format!(
            "{spelled} passes through {through}, a name the kernel resolves for each process on \
             its own; name PREFIX by a path every process of the build resolves alike"
        );
        assert_eq!(reason, expected);
    }
    assert!(fs::read_dir(root.join("empty")).unwrap().next().is_none());
    assert!(!root.join("absent").exists());
}

/// The kernel fills the fields its answer's mask names. An answer without `STATX_INO` holds no
/// inode to compare, and one without `STATX_MNT_ID` holds no mount.
#[test]
fn a_statx_answer_without_the_inode_is_a_failed_read() {
    // SAFETY: all-zero bytes are valid for the integer fields of `statx`.
    let mut found: libc::statx = unsafe { std::mem::zeroed() };
    (found.stx_dev_major, found.stx_dev_minor) = (8, 1);
    (found.stx_ino, found.stx_mnt_id) = (7, 9);
    found.stx_mask = libc::STATX_MNT_ID | libc::STATX_MODE;
    let error = read(&found).expect_err("the answer names no inode");
    assert_eq!(error.to_string(), "the kernel's statx answered no inode");
    found.stx_mask = libc::STATX_INO;
    let seen = read(&found).unwrap();
    let numbers = Identity {
        device: libc::makedev(8, 1),
        inode: 7,
    };
    assert_eq!(
        (seen.identity, seen.mount, seen.holder),
        (numbers, None, None)
    );
    found.stx_mask = libc::STATX_INO | libc::STATX_MNT_ID;
    assert_eq!(read(&found).unwrap().mount, Some(9));
    (found.stx_uid, found.stx_mode) = (1000, 0o40755);
    for mask in [libc::STATX_UID, libc::STATX_MODE] {
        found.stx_mask = libc::STATX_INO | mask;
        assert_eq!(read(&found).unwrap().holder, None, "{mask:#x}");
    }
    found.stx_mask = libc::STATX_INO | libc::STATX_UID | libc::STATX_MODE;
    assert_eq!(read(&found).unwrap().holder, Some((1000, 0o40755)));
}

#[test]
fn a_directory_is_private_where_the_build_s_user_owns_it_and_no_other_user_writes_it() {
    let seen = |holder| Seen {
        identity: Identity {
            device: 1,
            inode: 2,
        },
        mount: None,
        holder,
    };
    for mode in [0o40755, 0o40700, 0o40750, 0o41755, 0o42755, 0o40555] {
        assert_eq!(private(&seen(Some((7, mode))), 7), Ok(()), "{mode:o}");
    }
    for (mode, shown) in [
        (0o40775, "0775"),
        (0o40757, "0757"),
        (0o40777, "0777"),
        (0o41777, "1777"),
        (0o42770, "2770"),
        (0o40702, "0702"),
    ] {
        let reason = format!("has mode {shown}, which lets its group or others write it");
        assert_eq!(private(&seen(Some((7, mode))), 7), Err(reason));
    }
    let other = "belongs to user 0, and user 7 runs the build";
    assert_eq!(private(&seen(Some((0, 0o40755))), 7), Err(other.into()));
    let unread = "cannot be looked up: the kernel's statx answered no owner and mode";
    assert_eq!(private(&seen(None), 7), Err(unread.into()));
}

#[test]
fn a_prefix_is_refused_where_its_group_or_others_can_write_it_or_its_parent() {
    let scratch = Scratch::new("prefix-private");
    let root = &scratch.0;
    if !in_list(root) {
        return;
    }
    for (name, mode, admitted) in [
        ("mode-0755", 0o755, true),
        ("mode-0700", 0o700, true),
        ("mode-0775", 0o775, false),
        ("mode-0777", 0o777, false),
        ("mode-1777", 0o1777, false),
    ] {
        let directory = root.join(name);
        fs::create_dir(&directory).unwrap();
        fs::set_permissions(&directory, fs::Permissions::from_mode(mode)).unwrap();
        let shared = format!("has mode {mode:04o}, which lets its group or others write it");
        let got = resolved(directory.as_os_str()).map(|admitted| admitted.path);
        let reason = format!(
            "{} {shared}; the controlled build installs into a directory its own user owns and \
             alone writes",
            directory.display()
        );
        let expected = if admitted {
            Ok(directory.clone())
        } else {
            Err(reason)
        };
        assert_eq!(got, expected, "{name}");
        let under = directory.join("absent");
        let got = resolved(under.as_os_str()).map(|admitted| admitted.path);
        let reason = format!(
            "{} names no entry, and its parent {} {shared}; the controlled build makes PREFIX \
             in a directory its own user owns and alone writes",
            under.display(),
            directory.display()
        );
        let expected = if admitted {
            Ok(under.clone())
        } else {
            Err(reason)
        };
        assert_eq!(got, expected, "{name}: an absent PREFIX under it");
        assert!(!under.exists(), "{name}");
    }
}

/// `on_procfs` opens the entry itself through `O_PATH`, which needs no read access to it and
/// follows no link at its last name: a link to a procfs entry and a directory of mode 0000 each
/// open and stand on the scratch directory's file system.
#[test]
fn an_entry_stands_on_procfs_where_the_kernel_mounted_one_there() {
    let scratch = Scratch::new("prefix-procfs");
    let root = &scratch.0;
    symlink("/proc/self", root.join("link")).unwrap();
    let closed = root.join("closed");
    fs::create_dir(&closed).unwrap();
    let _restored = Restricted::new(&closed, 0o000);
    for (entry, on) in [
        (Path::new("/proc"), true),
        (Path::new("/proc/self"), true),
        (Path::new("/proc/self/cwd"), true),
        (Path::new("/"), false),
        (root.as_path(), false),
        (&root.join("link"), false),
        (&closed, false),
        (&root.join("absent"), false),
    ] {
        assert_eq!(on_procfs(entry).ok(), Some(on), "{}", entry.display());
    }
    let under_a_file = on_procfs(Path::new("/proc/self/status/under"));
    assert!(
        under_a_file.is_err(),
        "a lookup below a file is no absent entry"
    );
}
