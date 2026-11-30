//! Each test removes its scratch directory before an outcome assertion can panic.

use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use super::fixture::{BDF, Live};
use super::lock::DeviceLock;

fn scratch(prefix: &str) -> PathBuf {
    let base = std::path::absolute(std::env::temp_dir()).unwrap();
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

fn overflow_uid() -> u32 {
    fs::read_to_string("/proc/sys/kernel/overflowuid")
        .unwrap()
        .trim_end()
        .parse()
        .unwrap()
}

type Taken = (
    u32,
    Result<(), io::ErrorKind>,
    Result<(), io::ErrorKind>,
    Result<(), io::ErrorKind>,
);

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
    let _live = Live::enter();
    let control = scratch("lock-directory-control");
    set_mode(&control, 0o300);
    let probe = kind(&fs::read_dir(&control));
    set_mode(&control, 0o700);
    fs::remove_dir(&control).unwrap();
    let dir = scratch("lock-directory-owner");
    let owner = fs::metadata(&dir).unwrap().uid();
    let overflow = overflow_uid();
    let others: Vec<u32> = [0, owner.wrapping_add(1)]
        .into_iter()
        .filter(|&other| other != owner && other != overflow)
        .collect();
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
        (mode, listing, kind(&first), second)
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
            taken: [(0o700, Ok(())), (0o300, probe)].map(|(mode, listing)| (
                mode,
                listing,
                Ok(()),
                Err(io::ErrorKind::WouldBlock)
            )),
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
    let links = ["dangling", "to-file", "to-dir"]
        .map(|name| (name, kind(&DeviceLock::acquire(&base.join(name), BDF))));
    let bits = opened
        .each_ref()
        .map(|name| kind(&DeviceLock::acquire(&base.join(name), BDF)));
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

/// The lock directory's path fits `PATH_MAX`, but the joined entry path exceeds it.
#[test]
fn the_lock_entry_opens_in_the_checked_directory_where_its_joined_path_exceeds_path_max() {
    let _live = Live::enter();
    let base = scratch("lock-directory-long");
    let entry = format!("{BDF}.lock");
    let limit = usize::try_from(libc::PATH_MAX).unwrap();
    // `PATH_MAX` includes the terminating NUL, leaving `fits` bytes for the pathname; each generated component is no
    // longer than the scratch directory's own name, which this file system accepted.
    let fits = limit - 1;
    let component = base.file_name().unwrap().len();
    let mut dir = base.clone();
    while dir.as_os_str().len() + 2 <= fits {
        let room = fits - dir.as_os_str().len() - 1;
        dir.push("d".repeat(room.min(component)));
    }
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

const ENTRY_PATH: &str = r#"format!("/proc/thread-self/fd/{}/{bdf}.lock", held.as_raw_fd())"#;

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

fn body<'a>(tokens: &[&'a str], function: &str) -> Option<Vec<&'a str>> {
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

fn code_lines(source: &str) -> String {
    source
        .lines()
        .map(|line| line.split("//").next().unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n")
}

fn entry_open_findings(source: &str) -> Vec<String> {
    let code = code_lines(source);
    let tokens = crate::oracle::guard_tests::tokens(source);
    let Some(body) = body(&tokens, "acquire_for_owner") else {
        return vec!["no body of fn acquire_for_owner".to_owned()];
    };
    let mut found = Vec::new();
    if code.matches(OWNER_READ).count() != 1 {
        found.push("the owner is not read once from /proc/thread-self and passed on".to_owned());
    }
    if code.matches(ENTRY_PATH).count() != 1 {
        found.push(format!(
            "the entry path {ENTRY_PATH} stands other than once"
        ));
    }
    if count(&body, &["let", "meta"]) != 1 || count(&body, &META) != 1 {
        found.push("meta is not read once from held's descriptor".to_owned());
    }
    if count(&body, &HELD) != 1 {
        found.push("held is not the open_directory descriptor of dir".to_owned());
    }
    if count(&body, &["let", "path"]) != 1 || count(&body, &BY_DESCRIPTOR) != 1 {
        found.push("path is not built once from held's descriptor number".to_owned());
    }
    let calls: Vec<usize> = (1..body.len())
        .filter(|&at| body[at - 1] == "lock_file" && body[at] == "(")
        .collect();
    let argument_ok = calls.len() == 1
        && body[calls[0] + 1..]
            .get(..ENTRY_ARGUMENT.len())
            .is_some_and(|argument| argument == ENTRY_ARGUMENT)
        && body.get(calls[0] + 1 + ENTRY_ARGUMENT.len()) == Some(&",");
    if !argument_ok {
        found.push("lock_file is not called once with Path::new(&path)".to_owned());
    }
    found
}

/// The source check requires `DeviceLock::acquire` to read the owner once from `/proc/thread-self` and pass it on,
/// and `acquire_for_owner` to read its metadata from the `open_directory(dir)` descriptor and open the entry once
/// through that descriptor's `/proc/thread-self/fd` path. The source check counts `OWNER_READ` and `ENTRY_PATH` in
/// the code portion of each line. The test inspects source text because a single call holds both the checks and the
/// open.
#[test]
fn the_lock_entry_opens_through_the_checked_directory_descriptor_in_the_lock_source() {
    let source = LOCK_SOURCE;
    let controls = [
        (
            "lock_file(Path::new(&path), 0o600)",
            "lock_file(&dir.join(format!(\"{bdf}.lock\")), 0o600)".to_owned(),
        ),
        (
            r#"let path = format!("/proc/thread-self/fd/{}"#,
            format!("// {ENTRY_PATH}\n        let path = format!(\"/proc/self/fd/{{}}"),
        ),
        (
            &format!("let path = {ENTRY_PATH};"),
            format!(
                "let path = {}; // {ENTRY_PATH}",
                ENTRY_PATH.replace("/proc/thread-self/fd", "/proc/self/fd")
            ),
        ),
        (
            r#"let owner = fs::metadata("/proc/thread-self")?"#,
            format!("// {OWNER_READ}\n        let owner = fs::metadata(\"/proc/self\")?"),
        ),
        ("held.metadata()?", "fs::metadata(dir)?".to_owned()),
    ];
    let findings = controls.each_ref().map(|(from, to)| {
        let planted = source.replacen(from, to, 1);
        (planted != source, entry_open_findings(&planted))
    });
    assert_eq!(
        (entry_open_findings(source), findings),
        (
            Vec::<String>::new(),
            [
                "lock_file is not called once with Path::new(&path)".to_owned(),
                format!("the entry path {ENTRY_PATH} stands other than once"),
                format!("the entry path {ENTRY_PATH} stands other than once"),
                "the owner is not read once from /proc/thread-self and passed on".to_owned(),
                "meta is not read once from held's descriptor".to_owned(),
            ]
            .map(|finding| (true, vec![finding]))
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
