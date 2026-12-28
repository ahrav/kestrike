//! Each test removes its scratch directory before an outcome assertion can panic.

use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use super::behind_open_tests::StandIn;
use super::fixture::{BDF, Live};
use super::lock::{DeviceLock, ROUTE_STEP_LOCK, RouteStepLock, overflow_uid_at};

fn scratch(prefix: &str) -> PathBuf {
    let base = super::fixture::temp_base();
    let dir = crate::scratch::own_dir(&base, prefix, 0o700);
    set_mode(&dir, 0o700);
    dir
}

fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn kind<T>(result: &io::Result<T>) -> Result<(), io::ErrorKind> {
    result.as_ref().map(drop).map_err(io::Error::kind)
}

fn umask() -> u32 {
    let status = fs::read_to_string("/proc/thread-self/status").unwrap();
    let field = status
        .lines()
        .find_map(|line| line.strip_prefix("Umask:"))
        .unwrap();
    u32::from_str_radix(field.trim(), 8).unwrap()
}

fn require_a_mode_showing_umask() {
    let umask = umask();
    assert!(
        umask & 0o700 == 0 && umask & 0o066 != 0o066,
        "the umask {umask:03o} clears an owner bit or every group and other read and write bit of a new entry, \
         so a wider mode the lock requests reads as the expected one; run this test under a umask such as 022"
    );
}

fn require_a_umask_that_keeps_the_owner_s_bits() {
    let umask = umask();
    assert_eq!(
        umask & 0o700,
        0,
        "the umask {umask:03o} clears an owner bit of each directory this test makes"
    );
}

/// A path under `base` of `PATH_MAX - 2` or `PATH_MAX - 1` bytes: it fits `PATH_MAX`, and the path of an entry
/// joined to it exceeds `PATH_MAX`. The caller makes the path's directories.
fn directory_at_the_limit_under(base: &Path) -> PathBuf {
    // `PATH_MAX` includes the terminating NUL, leaving `fits` bytes for the pathname; each generated component is no
    // longer than the scratch directory's own name, which this file system accepted.
    let fits = usize::try_from(libc::PATH_MAX).unwrap() - 1;
    let component = base.file_name().unwrap().len();
    let mut dir = base.to_path_buf();
    while dir.as_os_str().len() + 2 <= fits {
        let room = fits - dir.as_os_str().len() - 1;
        dir.push("d".repeat(room.min(component)));
    }
    dir
}

fn overflow_uid() -> u32 {
    fs::read_to_string("/proc/sys/kernel/overflowuid")
        .unwrap()
        .trim_end()
        .parse()
        .unwrap()
}

fn other_users(owner: u32) -> Vec<u32> {
    let overflow = overflow_uid();
    [0, 1, 2]
        .into_iter()
        .filter(|&other| other != owner && other != overflow)
        .collect()
}

fn another_user(owner: u32) -> u32 {
    other_users(owner)[0]
}

fn listed(dir: &Path) -> Result<Vec<String>, io::ErrorKind> {
    let mut names = Vec::new();
    for entry in fs::read_dir(dir).map_err(|error| error.kind())? {
        let name = entry.map_err(|error| error.kind())?.file_name();
        names.push(name.to_string_lossy().into_owned());
    }
    names.sort();
    Ok(names)
}

/// Counts this thread's open descriptors whose link equals `dir`. `dir` must be canonical because procfs reports
/// the resolved path for directory descriptors. A descriptor on an unlinked directory is outside the count: its
/// link reads as the path with ` (deleted)` behind it, a text the count does not compare.
///
/// The listing holds the descriptors of the table this thread shares, those of the other test threads of that
/// table among them. The count passes over two failures of a link's read and returns every other failure as its
/// error:
///
/// - `NotFound`: the descriptor closed behind the listing.
/// - `ENAMETOOLONG`: the kernels this project runs on write a link's text into `PATH_MAX` bytes and fail the
///   read of a path that exceeds them with its terminator and, for an unlinked file, its ` (deleted)`; a kernel
///   whose buffer is one page of another size reads otherwise. A lock entry whose joined path exceeds `PATH_MAX`
///   reads so for as long as its lock is held. The count passes over this failure where `dir` fits `PATH_MAX`
///   with its terminator: a text that fails so is longer than `dir`, the one text the count compares, and the
///   link of each descriptor on `dir` reads whole. Where `dir` does not fit, the failure is the count's error.
fn descriptors_of(dir: &Path) -> Result<usize, io::ErrorKind> {
    let limit = usize::try_from(libc::PATH_MAX).unwrap();
    let dir_reads_whole = dir.as_os_str().len() < limit;
    let mut count = 0;
    for entry in fs::read_dir("/proc/thread-self/fd").map_err(|error| error.kind())? {
        match fs::read_link(entry.map_err(|error| error.kind())?.path()) {
            Ok(target) if target == dir => count += 1,
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) if dir_reads_whole && error.raw_os_error() == Some(libc::ENAMETOOLONG) => {}
            Err(error) => return Err(error.kind()),
        }
    }
    Ok(count)
}

/// A descriptor of `dir` at a number above `floor`: a copy by `F_DUPFD_CLOEXEC` whose least number is
/// `floor + 1`, with the descriptor it copies closed at return. The kernel lists a descriptor table in the order
/// of its numbers, so a count meets the descriptor `floor` ahead of the returned one.
fn descriptor_above(floor: std::os::fd::RawFd, dir: &Path) -> std::os::fd::OwnedFd {
    use std::os::fd::{AsRawFd, FromRawFd};
    let opened = fs::File::open(dir).unwrap();
    // SAFETY: `fcntl` takes the descriptor, the command and the least number by value.
    let copy = unsafe { libc::fcntl(opened.as_raw_fd(), libc::F_DUPFD_CLOEXEC, floor + 1) };
    assert!(copy >= 0, "{}", io::Error::last_os_error());
    // SAFETY: `F_DUPFD_CLOEXEC` gave this caller sole ownership of `copy`.
    unsafe { std::os::fd::OwnedFd::from_raw_fd(copy) }
}

#[derive(Debug, PartialEq, Eq)]
struct Taken {
    mode: u32,
    listing: Result<(), io::ErrorKind>,
    first: Result<(), io::ErrorKind>,
    second: Result<(), io::ErrorKind>,
    entry_is_a_file_within_0o600: bool,
}

#[derive(Debug, PartialEq, Eq)]
struct Observed {
    unowned: Vec<Result<(), io::ErrorKind>>,
    message: Option<String>,
    left: Vec<String>,
    link_placed: bool,
    unowned_at_link: Vec<Result<(), io::ErrorKind>>,
    owned_at_link: Result<(), Option<i32>>,
    target_absent: bool,
    taken: [Taken; 2],
}

#[test]
fn a_lock_directory_another_user_owns_is_refused_before_a_lock_entry_is_opened_or_made() {
    require_a_mode_showing_umask();
    let _live = Live::enter();
    let control = scratch("lock-directory-control");
    set_mode(&control, 0o300);
    let probe = kind(&fs::read_dir(&control));
    set_mode(&control, 0o700);
    fs::remove_dir(&control).unwrap();
    let dir = scratch("lock-directory-owner");
    let owner = fs::metadata(&dir).unwrap().uid();
    let others = other_users(owner);
    let refused = |dir: &Path| {
        others
            .iter()
            .map(|&other| kind(&DeviceLock::acquire_expecting_owner(dir, BDF, other)))
            .collect::<Vec<_>>()
    };
    let unowned = refused(&dir);
    let message = DeviceLock::acquire_expecting_owner(&dir, BDF, others[0])
        .err()
        .map(|error| error.to_string());
    let left = names(&dir);
    let target = dir.join("missing-target");
    let entry = dir.join(format!("{BDF}.lock"));
    let link_placed = symlink(&target, &entry).is_ok();
    let unowned_at_link = refused(&dir);
    let owned_at_link = DeviceLock::acquire_expecting_owner(&dir, BDF, owner)
        .map(drop)
        .map_err(|error| error.raw_os_error());
    let target_absent = matches!(
        fs::symlink_metadata(&target),
        Err(error) if error.kind() == io::ErrorKind::NotFound
    );
    let taken = [0o700, 0o300].map(|mode| {
        let _ = fs::remove_file(&entry);
        set_mode(&dir, mode);
        let listing = kind(&fs::read_dir(&dir));
        let first = DeviceLock::acquire_expecting_owner(&dir, BDF, owner);
        let second = kind(&DeviceLock::acquire_expecting_owner(&dir, BDF, owner));
        let entry_is_a_file_within_0o600 = fs::symlink_metadata(&entry)
            .is_ok_and(|meta| meta.is_file() && meta.mode() & 0o7177 == 0);
        Taken {
            mode,
            listing,
            first: kind(&first),
            second,
            entry_is_a_file_within_0o600,
        }
    });
    set_mode(&dir, 0o700);
    fs::remove_dir_all(&dir).unwrap();
    let observed = Observed {
        unowned,
        message,
        left,
        link_placed,
        unowned_at_link,
        owned_at_link,
        target_absent,
        taken,
    };
    let refusals = vec![Err(io::ErrorKind::PermissionDenied); others.len()];
    assert_eq!(
        observed,
        Observed {
            unowned: refusals.clone(),
            message: Some(format!(
                "device lock directory {} has owner {owner}, expected owner {}",
                dir.display(),
                others[0]
            )),
            left: Vec::new(),
            link_placed: true,
            unowned_at_link: refusals,
            owned_at_link: Err(Some(libc::ELOOP)),
            target_absent: true,
            taken: [(0o700, Ok(())), (0o300, probe)].map(|(mode, listing)| Taken {
                mode,
                listing,
                first: Ok(()),
                second: Err(io::ErrorKind::WouldBlock),
                entry_is_a_file_within_0o600: true,
            }),
        }
    );
}

const BITS: [u32; 6] = [0o040, 0o020, 0o010, 0o004, 0o002, 0o001];

const SEED: &[u8] = b"seed";

#[test]
fn each_refused_state_of_the_lock_directory_path_keeps_its_code() {
    let base = scratch("lock-directory-states");
    symlink(base.join("absent"), base.join("dangling")).unwrap();
    fs::File::create_new(base.join("file"))
        .unwrap()
        .write_all(SEED)
        .unwrap();
    symlink(base.join("file"), base.join("to-file")).unwrap();
    let real = base.join("real");
    fs::create_dir(&real).unwrap();
    set_mode(&real, 0o700);
    symlink(&real, base.join("to-dir")).unwrap();
    let opened = BITS.map(|bit| format!("bit-{bit:03o}"));
    for (name, bit) in opened.iter().zip(BITS) {
        fs::create_dir(base.join(name)).unwrap();
        set_mode(&base.join(name), 0o700 | bit);
    }
    let acquired = |name: &str| DeviceLock::acquire(&base.join(name), BDF);
    let text = |refused: &io::Result<DeviceLock>| refused.as_ref().err().map(io::Error::to_string);
    let link = acquired("to-dir");
    let links = [
        ("dangling", kind(&acquired("dangling"))),
        ("to-file", kind(&acquired("to-file"))),
        ("to-dir", kind(&link)),
    ];
    let link_text = text(&link);
    let bits = opened.each_ref().map(|name| acquired(name));
    let bit_texts = bits.each_ref().map(text);
    let bits = bits.each_ref().map(kind);
    let listed = names(&base);
    let content = fs::read(base.join("file")).map_err(|error| error.kind());
    let held = names(&real);
    let bit_entries = opened.each_ref().map(|name| names(&base.join(name)));
    fs::remove_dir_all(&base).unwrap();
    assert_eq!(
        links,
        [
            ("dangling", Err(io::ErrorKind::AlreadyExists)),
            ("to-file", Err(io::ErrorKind::AlreadyExists)),
            ("to-dir", Err(io::ErrorKind::PermissionDenied)),
        ]
    );
    assert_eq!(bits, [Err(io::ErrorKind::PermissionDenied); 6]);
    // Each refusal of the directory names it and what the lock read of it: the link, and each mode with its bit.
    let named = |name: &str| format!("device lock directory {}", base.join(name).display());
    assert_eq!(
        link_text,
        Some(format!(
            "{} is a symbolic link to a directory, and a lock follows no link at its directory's name",
            named("to-dir")
        ))
    );
    let modes = BITS.map(|bit| {
        Some(format!(
            "{} is a directory of mode {:o}, and a lock takes a directory on which its group and other users \
             hold no permission",
            named(&format!("bit-{bit:03o}")),
            0o700 | bit
        ))
    });
    assert_eq!(bit_texts, modes);
    let mut expected: Vec<String> = ["dangling", "file", "real", "to-dir", "to-file"]
        .map(String::from)
        .to_vec();
    expected.extend(opened);
    expected.sort();
    assert_eq!(
        (listed, content, held, bit_entries),
        (
            expected,
            Ok(SEED.to_vec()),
            Vec::<String>::new(),
            std::array::from_fn(|_| Vec::new())
        )
    );
}

/// ROUTE-STEP: the route-step lock holds its directory to the device lock's checks. A link to a directory, a
/// dangling link and a directory with a group permission bit refuse it with the code that refuses the device lock
/// there, and no entry is made in the link's target or in the directory with the bit. In a directory of the
/// caller's own it is taken, and its one entry is `route-step.lock`.
#[test]
fn the_route_step_lock_holds_its_directory_to_the_device_lock_s_checks() {
    let base = scratch("lock-directory-route-step");
    let real = base.join("real");
    fs::create_dir(&real).unwrap();
    set_mode(&real, 0o700);
    symlink(&real, base.join("to-dir")).unwrap();
    symlink(base.join("absent"), base.join("dangling")).unwrap();
    let open = base.join("group-write");
    fs::create_dir(&open).unwrap();
    set_mode(&open, 0o720);
    let refused = ["to-dir", "dangling", "group-write"].map(|name| {
        let dir = base.join(name);
        let device = kind(&DeviceLock::acquire(&dir, BDF));
        (kind(&RouteStepLock::acquire(&dir)), device)
    });
    // The link's target is listed ahead of the acquisition that makes its entry there.
    let behind_the_link = names(&real);
    let taken = kind(&RouteStepLock::acquire(&real));
    let (made, unmade) = (names(&real), names(&open));
    fs::remove_dir_all(&base).unwrap();
    let denied = Err(io::ErrorKind::PermissionDenied);
    let exists = Err(io::ErrorKind::AlreadyExists);
    assert_eq!(
        (refused, behind_the_link, taken, made, unmade),
        (
            [(denied, denied), (exists, exists), (denied, denied)],
            Vec::new(),
            Ok(()),
            vec![ROUTE_STEP_LOCK.to_owned()],
            Vec::new()
        ),
        "((the route-step lock's answer, the device lock's answer) for a link to a directory, a dangling link \
         and a directory with a group bit, the entries of the link's target behind the refusals, the lock in \
         a directory of the caller's own, that directory's entries, the entries of the directory with the bit)"
    );
}

/// The lock directory's path fits `PATH_MAX`, but the joined entry path exceeds it.
#[test]
fn the_lock_entry_opens_in_the_checked_directory_where_its_joined_path_exceeds_path_max() {
    require_a_umask_that_keeps_the_owner_s_bits();
    let _live = Live::enter();
    let base = scratch("lock-directory-long");
    let entry = format!("{BDF}.lock");
    let limit = usize::try_from(libc::PATH_MAX).unwrap();
    let dir = directory_at_the_limit_under(&base);
    let length = dir.as_os_str().len();
    let straddles = length < limit && length + 1 + entry.len() >= limit;
    fs::create_dir_all(&dir).unwrap();
    set_mode(&dir, 0o700);
    let by_path = fs::symlink_metadata(dir.join(&entry)).map_err(|error| error.raw_os_error());
    let first = DeviceLock::acquire(&dir, BDF);
    let second = kind(&DeviceLock::acquire(&dir, BDF));
    let listed = names(&dir);
    let taken = kind(&first);
    drop(first);
    fs::remove_dir_all(&base).unwrap();
    assert_eq!(
        (straddles, by_path.map(drop), taken, second, listed),
        (
            true,
            Err(Some(libc::ENAMETOOLONG)),
            Ok(()),
            Err(io::ErrorKind::WouldBlock),
            vec![entry]
        )
    );
}

const LOCK_SOURCE: &str = include_str!("lock.rs");

const OWNER_READ: &str = r#"let owner = fs::metadata("/proc/thread-self")?.uid();
        Self::acquire_for_owner(dir, bdf, owner)"#;

const META: [&str; 10] = [
    "let", "meta", "=", "held", ".", "metadata", "(", ")", "?", ";",
];

const ENTRY_PATH: &str = r#"format!("/proc/thread-self/fd/{}/{name}", held.as_raw_fd())"#;

const BY_DESCRIPTOR: [&str; 15] = [
    "let",
    "path",
    "=",
    "format",
    "!",
    "(",
    "\"\"",
    ",",
    "held",
    ".",
    "as_raw_fd",
    "(",
    ")",
    ")",
    ";",
];

const HELD: [&str; 8] = [
    "let",
    "held",
    "=",
    "match",
    "open_directory",
    "(",
    "dir",
    ")",
];

const ENTRY_ARGUMENT: [&str; 7] = ["Path", "::", "new", "(", "&", "path", ")"];

const MODE_CHECK: [&str; 10] = ["meta", ".", "mode", "(", ")", "&", "0o077", "!", "=", "0"];

const OWNER_CHECK: [&str; 10] = ["if", "meta", ".", "uid", "(", ")", "!", "=", "owner", "{"];

pub(super) fn body<'a>(tokens: &[&'a str], function: &str) -> Option<Vec<&'a str>> {
    let name = tokens
        .windows(2)
        .position(|pair| pair == ["fn", function])?;
    let open = name + tokens[name..].iter().position(|token| *token == "{")?;
    let mut depth = 0usize;
    for (at, token) in tokens.iter().enumerate().skip(open) {
        match *token {
            "{" => depth += 1,
            "}" => {
                depth -= 1;
                if depth == 0 {
                    return Some(tokens[open + 1..at].to_vec());
                }
            }
            _ => {}
        }
    }
    None
}

fn count(tokens: &[&str], run: &[&str]) -> usize {
    tokens
        .windows(run.len())
        .filter(|window| *window == run)
        .count()
}

const ACQUIRE: &str = "pub fn acquire(dir: &Path, bdf: &str) -> io::Result<Self>";

const ACQUIRE_FOR_OWNER: &str =
    "fn acquire_for_owner(dir: &Path, bdf: &str, owner: u32) -> io::Result<Self>";

const ENTRY: &str =
    "fn lock_directory_entry(dir: &Path, name: &str, owner: u32) -> io::Result<File>";

const ROUTE_STEP_ACQUIRE: &str =
    "pub(super) fn acquire_within(dir: &Path, bound: Duration) -> io::Result<Self>";

/// The device lock's one open of its entry.
const DEVICE_OPEN: &str =
    r#"let file = locked(lock_directory_entry(dir, &format!("{bdf}.lock"), owner)?)?;"#;

/// The route-step lock's read of its owner and its one open of its entry.
const ROUTE_STEP_OPEN: &str = r#"let owner = fs::metadata("/proc/thread-self")?.uid();
        let file = waited(lock_directory_entry(dir, ROUTE_STEP_LOCK, owner)?, bound)?;"#;

fn code_of(source: &str) -> String {
    let mut code = String::new();
    let mut rest = source;
    let mut depth = 0usize;
    while let Some(next) = rest.chars().next() {
        if rest.starts_with("/*") {
            depth += 1;
            rest = &rest[2..];
        } else if depth > 0 && rest.starts_with("*/") {
            depth -= 1;
            rest = &rest[2..];
        } else if depth == 0 && rest.starts_with("//") {
            rest = &rest[rest.find('\n').unwrap_or(rest.len())..];
        } else {
            if depth == 0 {
                code.push(next);
            }
            rest = &rest[next.len_utf8()..];
        }
    }
    code
}

fn count_in_body(code: &str, header: &str, text: &str) -> usize {
    let Some(open) = code
        .find(header)
        .and_then(|start| Some(start + code[start..].find('{')?))
    else {
        return 0;
    };
    let mut depth = 0usize;
    for (at, bracket) in code[open..].match_indices(['{', '}']) {
        if bracket == "{" {
            depth += 1;
        } else if depth == 1 {
            return code[open..open + at].matches(text).count();
        } else {
            depth -= 1;
        }
    }
    0
}

fn entry_open_findings(source: &str) -> Vec<String> {
    let code = code_of(source);
    let tokens = crate::oracle::guard_tests::tokens(source);
    let Some(body) = body(&tokens, "lock_directory_entry") else {
        return vec!["no body of fn lock_directory_entry".to_owned()];
    };
    let mut found = Vec::new();
    if count_in_body(&code, ACQUIRE, OWNER_READ) != 1 {
        found.push("the owner is not read once from /proc/thread-self and passed on".to_owned());
    }
    if count_in_body(&code, ACQUIRE_FOR_OWNER, DEVICE_OPEN) != 1 {
        found.push(
            "the device lock does not open its entry through lock_directory_entry".to_owned(),
        );
    }
    if count_in_body(&code, ROUTE_STEP_ACQUIRE, ROUTE_STEP_OPEN) != 1 {
        found.push(
            "the route-step lock does not read its thread's owner and open its entry through \
             lock_directory_entry"
                .to_owned(),
        );
    }
    if count_in_body(&code, ENTRY, &format!("let path = {ENTRY_PATH};")) != 1 {
        found.push(format!(
            "the entry path {ENTRY_PATH} stands other than once"
        ));
    }
    if count(&body, &["let", "meta"]) != 1 || count(&body, &META) != 1 {
        found.push("meta is not read once from held's descriptor".to_owned());
    }
    if count(&body, &MODE_CHECK) != 1 {
        found.push("meta's mode is not masked once with 0o077".to_owned());
    }
    if count(&body, &OWNER_CHECK) != 1 {
        found.push("meta's user ID is not compared once with the expected owner".to_owned());
    }
    if count(&body, &["let", "held"]) != 1 || count(&body, &HELD) != 1 {
        found.push("held is not the open_directory descriptor of dir".to_owned());
    }
    if count(&body, &["let", "path"]) != 1 || count(&body, &BY_DESCRIPTOR) != 1 {
        found.push("path is not built once from held's descriptor number".to_owned());
    }
    let first = |token: &str| body.iter().position(|at| *at == token);
    let read = first("overflow_uid");
    if count(&body, &["overflow_uid", "("]) != 1
        || count(&body, &["overflow_uid", "(", ")", "?"]) != 1
        || read >= first("open_directory")
        || read >= first("DirBuilder")
    {
        found.push(
            "the overflow user ID is not read once ahead of the directory's open and creation"
                .to_owned(),
        );
    }
    let calls: Vec<usize> = (1..body.len())
        .filter(|&at| body[at - 1] == "lock_entry" && body[at] == "(")
        .collect();
    let argument_ok = calls.len() == 1
        && body[calls[0] + 1..]
            .get(..ENTRY_ARGUMENT.len())
            .is_some_and(|argument| argument == ENTRY_ARGUMENT)
        && body.get(calls[0] + 1 + ENTRY_ARGUMENT.len()) == Some(&",");
    if !argument_ok {
        found.push("lock_entry is not called once with Path::new(&path)".to_owned());
    }
    found
}

/// The source check requires `DeviceLock::acquire` to read the owner once from `/proc/thread-self` and pass it on,
/// the route-step lock's `acquire_within` to read its owner there as well, each of the two locks to open its entry through
/// `lock_directory_entry` alone, and that function to read its metadata from the `open_directory(dir)` descriptor and
/// open the entry once through that descriptor's `/proc/thread-self/fd` path. The source check counts `OWNER_READ`,
/// `ENTRY_PATH` and each lock's open in the code portion of each line. The test inspects source text because a single
/// call holds both the checks and the open.
#[test]
fn the_lock_entry_opens_through_the_checked_directory_descriptor_in_the_lock_source() {
    let source = LOCK_SOURCE;
    let leader_s_table = ENTRY_PATH.replace("/proc/thread-self/fd", "/proc/self/fd");
    let decoy = format!(
        "{}\nfn decoy(held: &File, name: &str) -> String {{\n    let path = {ENTRY_PATH};\n    path\n}}\n",
        source.replacen(ENTRY_PATH, &leader_s_table, 1)
    );
    let controls = [
        (
            "lock_entry(Path::new(&path), 0o600)",
            "lock_entry(&dir.join(name), 0o600)".to_owned(),
        ),
        (
            r#"let path = format!("/proc/thread-self/fd/{}"#,
            format!("// {ENTRY_PATH}\n        let path = format!(\"/proc/self/fd/{{}}"),
        ),
        (
            &format!("let path = {ENTRY_PATH};"),
            format!("let path = {leader_s_table}; // {ENTRY_PATH}"),
        ),
        (
            r#"let owner = fs::metadata("/proc/thread-self")?"#,
            format!("// {OWNER_READ}\n        let owner = fs::metadata(\"/proc/self\")?"),
        ),
        (
            r#"let owner = fs::metadata("/proc/thread-self")?"#,
            format!("/* {OWNER_READ} */\n        let owner = fs::metadata(\"/proc/self\")?"),
        ),
        ("held.metadata()?", "fs::metadata(dir)?".to_owned()),
        (
            "meta.mode() & 0o077",
            "fs::symlink_metadata(dir)?.mode() & 0o077".to_owned(),
        ),
        (
            "if meta.uid() != owner",
            "if meta.gid() != owner".to_owned(),
        ),
        (
            "let path = ",
            "let held = open_directory(dir)?;\n        let path = ".to_owned(),
        ),
        (
            &format!("let path = {ENTRY_PATH};"),
            format!("let path = {leader_s_table}; /* {ENTRY_PATH} */"),
        ),
        (
            &format!("let path = {ENTRY_PATH};"),
            format!("let _spare = {ENTRY_PATH};\n        let path = {leader_s_table};"),
        ),
        (
            "if owner == overflow_uid()? {",
            "let _early = open_directory(dir);\n        if owner == overflow_uid()? {".to_owned(),
        ),
        (
            "if owner == overflow_uid()? {",
            "let _ = overflow_uid();\n        if owner == overflow_uid()? {".to_owned(),
        ),
        (
            "if owner == overflow_uid()? {",
            "if owner == overflow_uid().unwrap_or(0) {".to_owned(),
        ),
        (
            r#"locked(lock_directory_entry(dir, &format!("{bdf}.lock"), owner)?)?"#,
            r#"locked(lock_entry(&dir.join(format!("{bdf}.lock")), 0o600)?)?"#.to_owned(),
        ),
        (
            "waited(lock_directory_entry(dir, ROUTE_STEP_LOCK, owner)?, bound)?",
            "waited(lock_entry(&dir.join(ROUTE_STEP_LOCK), 0o600)?, bound)?".to_owned(),
        ),
        (
            ROUTE_STEP_OPEN,
            ROUTE_STEP_OPEN.replace("/proc/thread-self", "/proc/self"),
        ),
    ];
    let findings = controls.each_ref().map(|(from, to)| {
        let planted = source.replacen(from, to, 1);
        (planted != source, entry_open_findings(&planted))
    });
    assert_eq!(
        (
            entry_open_findings(source),
            findings,
            entry_open_findings(&decoy)
        ),
        (
            Vec::<String>::new(),
            [
                "lock_entry is not called once with Path::new(&path)".to_owned(),
                format!("the entry path {ENTRY_PATH} stands other than once"),
                format!("the entry path {ENTRY_PATH} stands other than once"),
                "the owner is not read once from /proc/thread-self and passed on".to_owned(),
                "the owner is not read once from /proc/thread-self and passed on".to_owned(),
                "meta is not read once from held's descriptor".to_owned(),
                "meta's mode is not masked once with 0o077".to_owned(),
                "meta's user ID is not compared once with the expected owner".to_owned(),
                "held is not the open_directory descriptor of dir".to_owned(),
                format!("the entry path {ENTRY_PATH} stands other than once"),
                format!("the entry path {ENTRY_PATH} stands other than once"),
                "the overflow user ID is not read once ahead of the directory's open and creation"
                    .to_owned(),
                "the overflow user ID is not read once ahead of the directory's open and creation"
                    .to_owned(),
                "the overflow user ID is not read once ahead of the directory's open and creation"
                    .to_owned(),
                "the device lock does not open its entry through lock_directory_entry".to_owned(),
                "the route-step lock does not read its thread's owner and open its entry through \
                 lock_directory_entry"
                    .to_owned(),
                "the route-step lock does not read its thread's owner and open its entry through \
                 lock_directory_entry"
                    .to_owned(),
            ]
            .map(|finding| (true, vec![finding])),
            vec![format!(
                "the entry path {ENTRY_PATH} stands other than once"
            )]
        )
    );
}

#[test]
fn a_failed_read_of_the_overflow_user_id_names_its_path_and_keeps_its_kind() {
    let base = scratch("lock-directory-overflow-read");
    let read = |name: &str, text: Option<&str>| {
        let path = base.join(name);
        if let Some(text) = text {
            fs::write(&path, text).unwrap();
        }
        overflow_uid_at(&path).map_err(|error| (error.kind(), error.to_string()))
    };
    let absent = read("absent", None);
    let texts = [
        "65534\n",
        "65534",
        " 65534\n",
        "65534 \n",
        "\n",
        "4294967296\n",
        "+1\n",
    ]
    .map(|text| read("text", Some(text)).map_err(|(kind, _)| kind));
    let malformed = read("text", Some("65534")).map_err(|(_, message)| message);
    let named = base.join("absent").display().to_string();
    let text_named = base.join("text").display().to_string();
    fs::remove_dir_all(&base).unwrap();
    let (kind, message) = absent.unwrap_err();
    assert_eq!(kind, io::ErrorKind::NotFound);
    assert!(message.contains(&named), "{message}");
    assert!(
        malformed
            .as_ref()
            .is_err_and(|message| message.contains(&text_named)),
        "{malformed:?}"
    );
    let invalid = Err(io::ErrorKind::InvalidData);
    assert_eq!(
        texts,
        [
            Ok(65534),
            invalid,
            invalid,
            invalid,
            invalid,
            invalid,
            invalid
        ]
    );
}

#[test]
fn the_overflow_user_id_read_refuses_a_fifo_without_a_writer_at_once_and_bounds_a_long_file() {
    use std::os::unix::fs::OpenOptionsExt;
    use std::time::{Duration, Instant};
    let base = scratch("lock-directory-overflow-bounds");
    let fifo = base.join("fifo");
    super::fixture::make_fifo(&fifo);
    let long = base.join("long");
    fs::write(&long, "7".repeat(1 << 20) + "\n").unwrap();
    let longest = base.join("longest");
    fs::write(&longest, "4294967295\n").unwrap();
    let (sent, received) = std::sync::mpsc::channel();
    let reader = fifo.clone();
    let reading = std::thread::spawn(move || {
        let _ = sent.send(overflow_uid_at(&reader).map_err(|error| error.kind()));
    });
    let from_fifo = received.recv_timeout(Duration::from_secs(10));
    let from_long = overflow_uid_at(&long).map_err(|error| (error.kind(), error.to_string().len()));
    let from_longest = overflow_uid_at(&longest).map_err(|error| error.kind());
    let released = Instant::now();
    while !reading.is_finished() && released.elapsed() < Duration::from_secs(10) {
        drop(
            fs::OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&fifo),
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let returned = reading.is_finished() && reading.join().is_ok();
    fs::remove_dir_all(&base).unwrap();
    assert_eq!(
        (
            from_fifo,
            from_long.map_err(|(kind, length)| (kind, length < 4096)),
            from_longest,
            returned
        ),
        (
            Ok(Err(io::ErrorKind::InvalidData)),
            Err((io::ErrorKind::InvalidData, true)),
            Ok(u32::MAX),
            true
        ),
        "(a FIFO without a writer within ten seconds, a file of one MiB of digits as (kind, a message under 4096 \
         bytes), u32::MAX with its line feed, the reader's thread returned within ten seconds of a writer's \
         first open of the FIFO)"
    );
}

#[test]
fn the_overflow_user_id_read_refuses_a_text_one_byte_over_its_bound_and_a_text_that_is_no_utf_8() {
    let base = scratch("lock-directory-overflow-texts");
    let path = base.join("text");
    let rows: [(&str, &[u8]); 4] = [
        ("the longest valid text", b"4294967295\n"),
        ("that text and one more line feed", b"4294967295\n\n"),
        (
            "eleven digits of the value 1 and a line feed",
            b"00000000001\n",
        ),
        ("a byte that is no UTF-8", b"\xff\n"),
    ];
    let seen = rows.map(|(row, text)| {
        fs::write(&path, text).unwrap();
        let read = overflow_uid_at(&path).map_err(|error| error.kind());
        (row, text.len(), read)
    });
    fs::remove_dir_all(&base).unwrap();
    let invalid = Err(io::ErrorKind::InvalidData);
    assert_eq!(
        seen,
        [
            ("the longest valid text", 11, Ok(u32::MAX)),
            ("that text and one more line feed", 12, invalid),
            ("eleven digits of the value 1 and a line feed", 12, invalid),
            ("a byte that is no UTF-8", 2, invalid),
        ],
        "(text, its bytes, the read): a read that kept the first eleven bytes would answer u32::MAX for the \
         second text, and a bound of twelve bytes would answer 1 for the third"
    );
}

#[test]
fn the_overflow_user_id_read_opens_a_regular_file_and_neither_a_fifo_nor_a_directory() {
    use std::cell::RefCell;
    use std::os::unix::fs::FileTypeExt;
    use std::rc::Rc;

    use super::fixture::{OpenWatch, data_opened, flags_at};
    use super::held_directory::{PINNED, opened_path};
    let base = scratch("lock-directory-overflow-opens");
    let (file, fifo, directory) = (base.join("file"), base.join("fifo"), base.join("directory"));
    fs::write(&file, "65534\n").unwrap();
    super::fixture::make_fifo(&fifo);
    fs::create_dir(&directory).unwrap();
    let control = data_opened(&fifo, || {
        drop(super::host::Host::regular(&fifo));
    });
    let seen = [&file, &fifo, &directory].map(|path| {
        let pin_alone = data_opened(path, || {
            let reference = libc::O_PATH | libc::O_NOFOLLOW | libc::O_NONBLOCK;
            drop(opened_path(path, reference, 0));
        });
        let watch = Rc::new(OpenWatch::on(path));
        let (at_pin, raised) = (Rc::clone(&watch), Rc::new(RefCell::new(None)));
        let (noted, pinned) = (Rc::clone(&raised), path.clone());
        PINNED.set(Some(Box::new(move || {
            let held = flags_at(&pinned);
            let held: Vec<bool> = held.iter().map(|flags| flags & libc::O_PATH != 0).collect();
            *noted.borrow_mut() = Some((at_pin.opened(), held));
        })));
        let read = overflow_uid_at(path).map_err(|error| error.kind());
        PINNED.set(None);
        let (at_pin, held) = raised.take().unzip();
        (read, at_pin == Some(pin_alone), held, watch.opened())
    });
    let null = Path::new("/dev/null");
    let device = fs::symlink_metadata(null).map(|found| found.file_type().is_char_device());
    let from_device = overflow_uid_at(null)
        .map_err(|error| super::OverflowUserRefusal::of(&error).map(|refusal| refusal.to_string()));
    fs::remove_dir_all(&base).unwrap();
    assert!(
        control,
        "the premise: an open of the FIFO for reading raises an event"
    );
    let refused = Err(io::ErrorKind::InvalidData);
    let by_path = || Some(vec![true]);
    assert_eq!(
        seen,
        [
            (Ok(65534), true, by_path(), true),
            (refused, true, by_path(), false),
            (refused, true, by_path(), false)
        ],
        "(the read, its pin ran the action and the watch held there what an `O_PATH` open of the path raises \
         alone, whether each descriptor that names the path at the pin holds `O_PATH` in the flags its \
         `fdinfo` entry states, an open of the path behind the pin raised an event) for [a regular file, a \
         FIFO, a directory]: a pin that opens for data holds no `O_PATH`, also on a kernel that raises an \
         open event at an `O_PATH` open"
    );
    assert!(
        matches!(device, Ok(true)),
        "the premise: `/dev/null` is a character device: {device:?}"
    );
    assert_eq!(
        from_device,
        Err(Some("path=/dev/null unread error=InvalidData".to_owned())),
        "the read of a character device: a read that opened it for data would answer its empty text as \
         malformed"
    );
}

#[test]
fn a_watch_answers_for_an_open_of_its_file_and_not_for_the_file_s_removal() {
    use super::fixture::data_opened;
    let base = scratch("lock-directory-watch");
    let file = base.join("file");
    fs::write(&file, "kept").unwrap();
    let opened = data_opened(&file, || drop(fs::File::open(&file)));
    let removed = data_opened(&file, || fs::remove_file(&file).unwrap());
    fs::remove_dir_all(&base).unwrap();
    assert_eq!(
        (opened, removed),
        (true, false),
        "(a watch behind an open of its file for reading, a watch behind the removal of its file, which the \
         kernel reports with a record that is no open)"
    );
}

#[test]
fn the_overflow_user_id_read_answers_the_pinned_file_where_another_is_renamed_onto_its_path() {
    use super::held_directory::PINNED;
    let base = scratch("lock-directory-overflow-pinned");
    let (path, other) = (base.join("overflowuid"), base.join("other"));
    fs::write(&path, "111\n").unwrap();
    fs::write(&other, "222\n").unwrap();
    let (from, to) = (other.clone(), path.clone());
    PINNED.set(Some(Box::new(move || fs::rename(&from, &to).unwrap())));
    let read = overflow_uid_at(&path).map_err(|error| error.kind());
    let renamed = PINNED.take().is_none();
    let named = overflow_uid_at(&path).map_err(|error| error.kind());
    fs::remove_dir_all(&base).unwrap();
    assert_eq!(
        (read, renamed, named),
        (Ok(111), true, Ok(222)),
        "(the read under which the rename ran behind the pin, the rename ran, a read of the path behind it): a \
         read that opened the path a second time would answer 222"
    );
}

#[test]
fn the_attach_s_error_tells_an_overflow_user_id_refusal_from_another_owner_s_directory() {
    use crate::storage::SpdkAttachError;
    let _live = Live::enter();
    let dir = scratch("lock-directory-attach-error");
    let owner = fs::metadata(&dir).unwrap().uid();
    let overflow = overflow_uid();
    let printed = |result: io::Result<()>| {
        result
            .map_err(|error| SpdkAttachError::of_device_lock(error).to_string())
            .err()
    };
    let expected_owner =
        printed(DeviceLock::acquire_expecting_owner(&dir, BDF, overflow).map(drop));
    let another_owner =
        printed(DeviceLock::acquire_expecting_owner(&dir, BDF, another_user(owner)).map(drop));
    fs::write(dir.join("text"), "65534").unwrap();
    let malformed = printed(overflow_uid_at(&dir.join("text")).map(drop));
    let unread = printed(overflow_uid_at(&dir.join("absent")).map(drop));
    let at = |name: &str| dir.join(name).display().to_string();
    let (text, absent) = (at("text"), at("absent"));
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!(
        [another_owner, expected_owner, malformed, unread],
        [
            "SpdkAttachError::DeviceLock error=PermissionDenied".to_owned(),
            format!(
                "SpdkAttachError::OverflowUser path=/proc/sys/kernel/overflowuid expected-owner={overflow}"
            ),
            format!("SpdkAttachError::OverflowUser path={text} malformed"),
            format!("SpdkAttachError::OverflowUser path={absent} unread error=NotFound"),
        ]
        .map(Some)
    );
}

#[test]
fn an_address_text_that_is_no_canonical_pci_address_is_refused_before_the_directory_is_made() {
    let _live = Live::enter();
    let base = scratch("lock-directory-address");
    let dir = base.join("absent");
    let refused = [
        "../x",
        "a/b",
        "",
        ".",
        "..",
        "/",
        "a\0b",
        "0000:00:1F.0",
        "00:1f.0",
        "0000:00:1f.8",
        "a..b",
    ]
    .map(|bdf| kind(&DeviceLock::acquire(&dir, bdf)));
    let absent = matches!(
        fs::symlink_metadata(&dir),
        Err(error) if error.kind() == io::ErrorKind::NotFound
    );
    let left = listed(&base);
    let taken = kind(&DeviceLock::acquire(&dir, BDF));
    let made = listed(&dir);
    fs::remove_dir_all(&base).unwrap();
    assert_eq!(
        (refused, absent, left, taken, made),
        (
            [Err(io::ErrorKind::InvalidInput); 11],
            true,
            Ok(Vec::new()),
            Ok(()),
            Ok(vec![format!("{BDF}.lock")])
        )
    );
}

#[test]
fn an_expected_owner_equal_to_the_overflow_user_id_is_refused_before_the_directory_is_touched() {
    let _live = Live::enter();
    let base = scratch("lock-directory-overflow");
    let overflow = overflow_uid();
    let dir = base.join("absent");
    let refused = DeviceLock::acquire_expecting_owner(&dir, BDF, overflow)
        .map(drop)
        .map_err(|error| (error.kind(), error.to_string()));
    let absent = matches!(
        fs::symlink_metadata(&dir),
        Err(error) if error.kind() == io::ErrorKind::NotFound
    );
    let listed = names(&base);
    fs::remove_dir_all(&base).unwrap();
    assert_eq!(
        (refused, absent, listed),
        (
            Err((
                io::ErrorKind::PermissionDenied,
                format!(
                    "device lock directory {} refused: expected owner {overflow} is the kernel's overflow user ID",
                    dir.display()
                )
            )),
            true,
            Vec::<String>::new()
        )
    );
}

#[test]
fn the_lock_directory_s_descriptor_is_closed_when_an_acquisition_returns() {
    let _live = Live::enter();
    let dir = fs::canonicalize(scratch("lock-directory-closed")).unwrap();
    let owner = fs::metadata(&dir).unwrap().uid();
    let other = another_user(owner);
    let control = fs::File::open(&dir);
    let seen = descriptors_of(&dir);
    drop(control);
    let before = descriptors_of(&dir);
    let first = DeviceLock::acquire_expecting_owner(&dir, BDF, owner);
    let taken = (kind(&first), descriptors_of(&dir));
    let second = kind(&DeviceLock::acquire_expecting_owner(&dir, BDF, owner));
    let held = (second, descriptors_of(&dir));
    drop(first);
    let third = kind(&DeviceLock::acquire_expecting_owner(&dir, BDF, other));
    let unowned = (third, descriptors_of(&dir));
    set_mode(&dir, 0o710);
    let fourth = kind(&DeviceLock::acquire_expecting_owner(&dir, BDF, owner));
    let open_to_group = (fourth, descriptors_of(&dir));
    set_mode(&dir, 0o700);
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!(
        (seen, before, taken, held, unowned, open_to_group),
        (
            Ok(1),
            Ok(0),
            (Ok(()), Ok(0)),
            (Err(io::ErrorKind::WouldBlock), Ok(0)),
            (Err(io::ErrorKind::PermissionDenied), Ok(0)),
            (Err(io::ErrorKind::PermissionDenied), Ok(0))
        ),
        "(the count with a descriptor of the directory held, the count behind its close; then four pairs of an \
         acquisition's answer and the count behind it: the first acquisition, a second while the first holds \
         the lock, one that expects another user as the owner, one of the directory at mode 710)"
    );
}

/// A file whose path exceeds `PATH_MAX` stays open in this thread's table, as the lock entry of a directory at
/// the limit does while its lock is held, and the read of its link fails with `ENAMETOOLONG`. That failure is the
/// case's premise and the first member of its assertion: a kernel whose buffer for a link's text is one page of
/// another size than `PATH_MAX` bytes reads that link whole, and the case fails there. The count of a directory
/// whose path fits `PATH_MAX` passes over that descriptor: it reads zero, one beside a descriptor of the
/// directory, and zero again behind that descriptor's close, for the scratch base and for the directory at the
/// limit beneath it alike. Each counted descriptor stands at a number above the file's, so the listing meets the
/// failing link first and a count of one shows that the count goes on behind it. The count of the file's own
/// path, which exceeds `PATH_MAX`, returns the failure as its error.
#[test]
fn the_descriptor_count_passes_over_a_link_past_path_max_but_no_link_of_its_directory() {
    use std::os::fd::AsRawFd;
    require_a_umask_that_keeps_the_owner_s_bits();
    let base = fs::canonicalize(scratch("lock-directory-count")).unwrap();
    let at_the_limit = directory_at_the_limit_under(&base);
    fs::create_dir_all(&at_the_limit).unwrap();
    let through = fs::File::open(&at_the_limit).unwrap();
    let past =
        fs::File::create(format!("/proc/thread-self/fd/{}/past", through.as_raw_fd())).unwrap();
    drop(through);
    let link = fs::read_link(format!("/proc/thread-self/fd/{}", past.as_raw_fd()))
        .map_err(|error| error.raw_os_error());
    let counts = [&base, &at_the_limit].map(|counted| {
        let beside = descriptors_of(counted);
        let held = descriptor_above(past.as_raw_fd(), counted);
        let above = held.as_raw_fd() > past.as_raw_fd();
        let with_one = descriptors_of(counted);
        drop(held);
        (beside, above, with_one, descriptors_of(counted))
    });
    let of_the_file = descriptors_of(&at_the_limit.join("past"));
    drop(past);
    fs::remove_dir_all(&base).unwrap();
    let each = (Ok(0), true, Ok(1), Ok(0));
    assert_eq!(
        (link, counts, of_the_file),
        (
            Err(Some(libc::ENAMETOOLONG)),
            [each, each],
            Err(io::ErrorKind::InvalidFilename)
        ),
        "(the link of the file past PATH_MAX; for the scratch base and for the directory at the limit, the \
         count beside that file, whether the counted descriptor's number is above the file's, the count with \
         that descriptor held, and the count behind its close; the count of the file's own path)"
    );
}

#[test]
fn a_lock_directory_an_acquisition_makes_is_the_caller_s_own_and_passes_through_the_owner_check() {
    require_a_mode_showing_umask();
    let _live = Live::enter();
    let base = scratch("lock-directory-made");
    let owner = fs::metadata(&base).unwrap().uid();
    let other = another_user(owner);
    let dir = base.join("above").join("locks");
    let refused = DeviceLock::acquire_expecting_owner(&dir, BDF, other)
        .map(drop)
        .map_err(|error| (error.kind(), error.to_string()));
    let made = fs::symlink_metadata(&dir)
        .map(|meta| (meta.is_dir(), meta.mode() & 0o7777, meta.uid()))
        .map_err(|error| error.kind());
    let left = listed(&dir);
    let taken = kind(&DeviceLock::acquire(&dir, BDF));
    fs::remove_dir_all(&base).unwrap();
    assert_eq!(
        (refused, made, left, taken),
        (
            Err((
                io::ErrorKind::PermissionDenied,
                format!(
                    "device lock directory {} has owner {owner}, expected owner {other}",
                    dir.display()
                )
            )),
            Ok((true, 0o700, owner)),
            Ok(Vec::new()),
            Ok(())
        )
    );
}

#[test]
fn acquire_refuses_a_directory_another_user_owns_where_the_host_shows_one() {
    let base = scratch("lock-directory-foreign");
    let own = fs::metadata(&base).unwrap().uid();
    fs::remove_dir(&base).unwrap();
    let dir = Path::new("/proc/1/fd");
    let foreign = fs::symlink_metadata(dir)
        .ok()
        .filter(|meta| meta.is_dir() && meta.mode() & 0o077 == 0 && meta.uid() != own)
        .map(|meta| meta.uid());
    let observed = foreign.map(|_| {
        let refused = DeviceLock::acquire(dir, BDF)
            .map(drop)
            .map_err(|error| (error.kind(), error.to_string()));
        let entry_made = fs::symlink_metadata(dir.join(format!("{BDF}.lock"))).is_ok();
        (refused, entry_made)
    });
    let expected = foreign.map(|owner| {
        let message = format!(
            "device lock directory {} has owner {owner}, expected owner {own}",
            dir.display()
        );
        (Err((io::ErrorKind::PermissionDenied, message)), false)
    });
    assert_eq!(observed, expected);
}

/// `overflow_uid_held` requires the opened file to reside on procfs (`0x9fa0`). For a scratch file outside procfs,
/// `overflow_uid_held` returns `InvalidData` even when the file contains a well-formed ID. For
/// `/proc/sys/kernel/overflowuid`, `overflow_uid_held` returns the overflow UID.
#[test]
fn the_overflow_user_id_is_read_from_a_file_of_a_proc_file_system_alone() {
    let dir = scratch("lock-directory-overflow-kind");
    let path = dir.join("overflowuid");
    fs::write(&path, "65534\n").unwrap();
    let held_to_proc = |path: &Path| {
        super::lock::overflow_uid_held(path).map_err(|error| (error.kind(), error.to_string()))
    };
    let held = held_to_proc(&path);
    let unheld = overflow_uid_at(&path).map_err(|error| error.kind());
    let kernel = Path::new("/proc/sys/kernel/overflowuid");
    let own = held_to_proc(kernel);
    let plain = overflow_uid_at(kernel).map_err(|error| error.kind());
    let named = format!("{}: its file system's type reads 0x", path.display());
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!(
        unheld,
        Ok(65534),
        "the control: the scratch file under no hold"
    );
    let (kind, message) = held.expect_err("a file of the scratch directory's file system");
    assert_eq!(kind, io::ErrorKind::InvalidData, "{message}");
    let proc = ", and the kernel's file stands on type 0x9fa0";
    assert!(
        message.starts_with(&named) && message.ends_with(proc),
        "{message}"
    );
    let own = own.expect("the kernel's own file passes the hold");
    assert_eq!(Ok(own), plain, "the kernel's file under no hold");
}

/// Callers can distinguish a missing overflow UID file from a failure to inspect the open file.
#[test]
fn the_overflow_user_id_read_reports_a_not_found_of_the_type_s_read_as_an_error_of_that_read() {
    let dir = scratch("lock-directory-overflow-type");
    let kernel = Path::new("/proc/sys/kernel/overflowuid");
    let shown = kernel.display().to_string();
    let held = |path: &Path| {
        super::lock::overflow_uid_held(path).map_err(|error| (error.kind(), error.to_string()))
    };
    let control = held(kernel);
    let absent = held(&dir.join("absent")).map_err(|(kind, _)| kind);
    let stand_in = StandIn::not_found("fstatfs", &shown, 0);
    let behind = held(kernel);
    let asked = stand_in.asked_of(&shown);
    drop(stand_in);
    fs::remove_dir_all(&dir).unwrap();
    control.expect("the control: the kernel's own file with no stand-in");
    assert_eq!(absent, Err(io::ErrorKind::NotFound), "an absent path");
    let (kind, message) = behind.expect_err("the type's read answers `ENOENT`");
    assert_eq!(kind, io::ErrorKind::Other, "{message}");
    let named = format!("{shown}: fstatfs of {shown} behind its open: ");
    assert!(message.starts_with(&named), "{message}");
    assert_eq!(
        asked,
        [("fstat", false), ("fstatfs", true)],
        "the reads the stand-in was asked for the kernel's file"
    );
}
