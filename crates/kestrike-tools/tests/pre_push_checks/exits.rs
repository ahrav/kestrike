//! The hook's cases of where and how a check starts and of the tool's own failures, started through the
//! tool: a check runs in a worktree of mode 0700 under `TMPDIR`, else `/tmp`, with the push's environment
//! and the tool's standard output, a `TMPDIR` that its group or other users can write and that has no
//! sticky bit is refused before the tool reads its input, and each failure of the tool's own steps exits
//! with its code after the worktree is removed.

use std::fs::{self, DirBuilder, File};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Stdio;

use super::chaos_checks::{CONTRACT_CHECK, JUDGES_RUN, contract_command};
use super::push::{
    Fixture, SELECTED, STUB, VALIDATOR, VERUS_PACKAGE, directory, executable, finished,
    spawn_with_input, which,
};
use crate::paths::tests::{Scratch, mount_of, other_mount};
use crate::scratch_support::scratch_root;

const PATHSPEC_MODES: [&str; 4] = [
    "GIT_LITERAL_PATHSPECS",
    "GIT_GLOB_PATHSPECS",
    "GIT_NOGLOB_PATHSPECS",
    "GIT_ICASE_PATHSPECS",
];

/// Before `git worktree add`, the wrapper logs the resolved path and the mode of the tool's worktree
/// directory to `STUB_LOG.where`.
pub const WHERE: &str = r#"if [ "$3" = worktree ] && [ "$4" = add ]; then (cd "$7" && pwd -P && ls -ld . | cut -c1-10) >> "$STUB_LOG.where"; fi"#;

fn reporting(fx: &Fixture) -> String {
    fx.wrap_git_around(WHERE);
    fx.commit(&[(VERUS_PACKAGE, "// reported\n")])
}

fn in_worktree(where_: &str, parent: &Path) {
    let tree = placed(where_, parent);
    assert!(!Path::new(tree).exists(), "{tree} is removed");
}

fn placed<'a>(where_: &'a str, parent: &Path) -> &'a str {
    let parent = fs::canonicalize(parent).expect("the parent resolves");
    let mut lines = where_.lines();
    let tree = lines.next().expect("the directory is logged");
    let name = tree
        .strip_prefix(&format!("{}/kestrike-pre-push-", parent.display()))
        .unwrap_or_else(|| panic!("{tree} lies under {}", parent.display()));
    assert_eq!(name.len(), 8, "{tree}");
    assert!(
        name.bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_'),
        "{tree}"
    );
    assert_eq!(lines.next(), Some("drwx------"), "{where_}");
    tree
}

#[test]
fn a_check_runs_in_the_pushed_tip_s_worktree_with_the_push_s_environment_and_output() {
    let mut fx = Fixture::checking();
    let head = fx.commit(&[SELECTED[0], (VALIDATOR, &format!("# env\n{STUB}"))]);
    fx.set("KESTRIKE_PUSH_MARK", "pushed");
    for mode in PATHSPEC_MODES {
        fx.set(mode, "1");
    }
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(run.stdout.is_empty());
    assert!(
        run.stderr
            .contains("\nerror output of chaos-validate-contract\n"),
        "{}",
        run.stderr
    );
    let env = fs::read_to_string(fx.logged(".env")).expect("the check logs its environment");
    let env: Vec<&str> = env.lines().collect();
    for present in [
        "KESTRIKE_PUSH_MARK=pushed",
        "GIT_NO_REPLACE_OBJECTS=1",
        &format!("STUB_LOG={}", fx.log.display()),
        &format!("TMPDIR={}", fx.tmp.display()),
    ] {
        assert!(env.contains(&present), "{present}: {env:?}");
    }
    for mode in PATHSPEC_MODES {
        assert!(
            !env.iter().any(|line| line.starts_with(&format!("{mode}="))),
            "{mode}: {env:?}"
        );
    }
    let where_ = fs::read_to_string(fx.logged(".where")).expect("the check logs its directory");
    in_worktree(&where_, &fx.top.join("target/pre-push.d"));
    assert_eq!(fx.worktrees(), 1);
    assert!(fx.left().is_empty(), "{:?}", fx.left());
}

fn unshared(fx: &Fixture, own_tmp: bool) -> Option<std::process::Command> {
    // SAFETY: `getuid` and `getgid` take no argument and touch no memory.
    let (user, group) = unsafe { (libc::getuid(), libc::getgid()) };
    let mapped = [
        "-U".to_owned(),
        format!("--map-user={user}"),
        format!("--map-group={group}"),
    ];
    let prepare = |program: &[&str]| {
        let mut command = fx.command("unshare");
        if own_tmp {
            command
                .args(["-U", "-m", "--map-root-user", "sh", "-c"])
                .arg(
                    "mount -t tmpfs -o mode=1777 tmpfs /tmp || exit 1; unshare \"$@\"; code=$?; \
                     ls -A /tmp > \"$LEFT_IN_TMP\" || exit 1; exit \"$code\"",
                )
                .env("LEFT_IN_TMP", left_in_tmp(fx));
            command.arg("sh");
        }
        command.args(&mapped).args(program);
        command
    };
    let run = |program: &[&str]| {
        prepare(program)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
    };
    let seen = "test -x \"$1\" && test -d \"$2\" && test -d \"$3\"";
    let top = fx.top.to_str().expect("the fixture's path is UTF-8");
    let temp = fx.temp.to_str().expect("the fixture's path is UTF-8");
    let visible = ["sh", "-c", seen, "sh", super::push::BINARY, top, temp];
    let layout = refused_inside(
        fs::read("/proc/sys/kernel/overflowuid").ok().as_deref(),
        fs::read("/proc/self/mountinfo").ok().as_deref(),
        user,
        &judged_inside(&fx.tmp, own_tmp),
    );
    if let Some(reason) = layout {
        eprintln!(
            "skipped: inside a user namespace the tool refuses this runner's layout: {reason}"
        );
        return None;
    }
    match run(&["true"]) {
        Ok(ran) if ran.status.success() => {
            if !run(&visible).is_ok_and(|ran| ran.status.success()) {
                eprintln!(
                    "skipped: the namespace's own /tmp covers the built tool or the fixture, \
                     which stand below the host's /tmp"
                );
                return None;
            }
            let mut command = prepare(&[super::push::BINARY]);
            command
                .arg(&fx.top)
                .args(["pre-push-checks", "origin", "url"]);
            Some(command)
        }
        Ok(ran) => {
            eprintln!(
                "skipped: this host starts no user namespace for the test's user: {}",
                String::from_utf8_lossy(&ran.stderr).trim()
            );
            None
        }
        Err(error) => {
            eprintln!("skipped: unshare does not start: {error}");
            None
        }
    }
}

/// `judged_inside` are the directories whose mounts of the host decide for a namespace: with a `/tmp`
/// of the namespace's own, which covers the host's, the root alone, and otherwise the host's `/tmp`
/// and `tmp`.
fn judged_inside(tmp: &Path, own_tmp: bool) -> Vec<&Path> {
    if own_tmp {
        vec![Path::new("/")]
    } else {
        vec![Path::new("/tmp"), tmp]
    }
}

/// `refused_inside` is why the tool, started in a user namespace that maps the user `me` alone,
/// refuses a scratch directory among `scratch` whatever its owners: `overflow`, the bytes of the
/// overflow file, hold no id or hold 0 or `me`, or `mounts`, the bytes of the mount listing, cannot be
/// read or name a FUSE mount or an ID-mapped one at a directory on the way to one of `scratch`. It is
/// `None` where neither holds. A mount point is compared by its listed bytes with the listing's octal
/// escapes read.
fn refused_inside(
    overflow: Option<&[u8]>,
    mounts: Option<&[u8]>,
    me: u32,
    scratch: &[&Path],
) -> Option<String> {
    match overflow.and_then(super::push::overflow_id) {
        None => return Some("/proc/sys/kernel/overflowuid reads as no id".to_owned()),
        Some(id) if id == 0 || id == me => {
            return Some(format!(
                "kernel.overflowuid is {id}, which root or the user reads as"
            ));
        }
        Some(_) => {}
    }
    let Some(mounts) = mounts else {
        return Some("/proc/self/mountinfo cannot be read".to_owned());
    };
    served_on_the_way(mounts, scratch)
}

fn served_on_the_way(mounts: &[u8], scratch: &[&Path]) -> Option<String> {
    served_by(mounts, scratch, |path| fs::canonicalize(path))
}

/// `served_by` names the first mount of `mounts`, the bytes of the mount listing, that is a FUSE
/// mount or an ID-mapped one at a directory on the way to one of `scratch`, as given or as `resolve`
/// returns it. It calls `resolve` once for each path of `scratch`, ahead of the listing's first
/// line, and judges a path whose resolution fails as given.
fn served_by(
    mounts: &[u8],
    scratch: &[&Path],
    resolve: impl Fn(&Path) -> std::io::Result<std::path::PathBuf>,
) -> Option<String> {
    use std::os::unix::ffi::OsStrExt;

    let unescaped = |field: &[u8]| {
        let mut bytes = Vec::new();
        let mut rest = field;
        while let Some((first, after)) = rest.split_first() {
            let octal = after
                .get(..3)
                .filter(|_| *first == b'\\')
                .and_then(|digits| std::str::from_utf8(digits).ok())
                .and_then(|digits| u8::from_str_radix(digits, 8).ok());
            match octal {
                Some(byte) => {
                    bytes.push(byte);
                    rest = &after[3..];
                }
                None => {
                    bytes.push(*first);
                    rest = after;
                }
            }
        }
        bytes
    };
    let resolved: Vec<_> = scratch
        .iter()
        .filter_map(|path| resolve(path).ok())
        .collect();
    let on_the_way = |point: &[u8]| {
        let ways = scratch
            .iter()
            .copied()
            .chain(resolved.iter().map(|path| path.as_path()));
        ways.flat_map(Path::ancestors)
            .any(|at| at.as_os_str().as_bytes() == point)
    };
    for line in mounts.split(|byte| *byte == b'\n') {
        let mut fields = line.split(|byte| *byte == b' ');
        let Some(point) = fields.nth(4) else {
            continue;
        };
        let mapped = fields.next().is_some_and(|options| {
            options
                .split(|byte| *byte == b',')
                .any(|o| o == b"idmapped")
        });
        let kind = fields
            .skip_while(|field| *field != b"-")
            .nth(1)
            .unwrap_or(b"");
        let served = [&b"fuse"[..], b"fuseblk"].iter().any(|name| {
            kind.strip_prefix(*name)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(b"."))
        });
        let point = unescaped(point);
        if !on_the_way(&point) {
            continue;
        }
        if served {
            return Some(format!(
                "{} is a mount of the type {}",
                String::from_utf8_lossy(&point),
                String::from_utf8_lossy(kind)
            ));
        }
        if mapped {
            return Some(format!(
                "{} is an ID-mapped mount",
                String::from_utf8_lossy(&point)
            ));
        }
    }
    None
}

#[test]
fn a_layout_the_tool_refuses_inside_a_user_namespace_is_named() {
    let fx = Fixture::checking();
    let scratch = [Path::new("/tmp"), fx.tmp.as_path()];
    let line = |point: &str, kind: &str| {
        let point: String = point
            .chars()
            .map(|letter| match letter {
                ' ' | '\t' | '\n' | '\\' => format!("\\{:03o}", u32::from(letter)),
                letter => letter.to_string(),
            })
            .collect();
        format!("31 1 0:58 / {point} rw,relatime shared:1 - {kind} source rw,user_id=0\n")
    };
    assert_eq!(
        line("/a b\\c", "fuse"),
        "31 1 0:58 / /a\\040b\\134c rw,relatime shared:1 - fuse source rw,user_id=0\n",
        "a mount point is written as the kernel lists it"
    );
    let spaced = fx.temp.join("a b");
    assert_eq!(
        refused_inside(
            Some(b"65534\n"),
            Some(line(spaced.to_str().expect("UTF-8"), "fuse").as_bytes()),
            1000,
            &[&spaced],
        ),
        Some(format!("{} is a mount of the type fuse", spaced.display())),
        "a mount point with a space is read whole"
    );
    let (real, link) = (fx.temp.join("deep/real"), fx.temp.join("link"));
    directory(&real, 0o700);
    symlink("deep/real", &link).expect("the link is made");
    let resolved = fs::canonicalize(&real).expect("the directory resolves");
    let above = resolved.parent().expect("the directory stands in one");
    let found = |point: &Path| Some(format!("{} is a mount of the type fuse", point.display()));
    for point in [resolved.as_path(), above, &link] {
        let listed = line(point.to_str().expect("UTF-8"), "fuse");
        assert_eq!(
            refused_inside(Some(b"65534\n"), Some(listed.as_bytes()), 1000, &[&link]),
            found(point),
            "a linked scratch path is judged as given and, with each directory above it, as resolved"
        );
    }
    let calls = std::cell::Cell::new(0);
    let counted = |path: &Path| {
        calls.set(calls.get() + 1);
        fs::canonicalize(path)
    };
    let elsewhere = line("/mnt/elsewhere", "fuse");
    let listed = [elsewhere, line(resolved.to_str().expect("UTF-8"), "fuse")].concat();
    assert_eq!(
        (served_by(listed.as_bytes(), &[&link], counted), calls.get()),
        (found(&resolved), 1),
        "a scratch path is resolved once for a listing of two lines"
    );
    let read = |overflow: Option<&str>, mounts: Option<&str>, me: u32| {
        let (overflow, mounts) = (overflow.map(str::as_bytes), mounts.map(str::as_bytes));
        refused_inside(overflow, mounts, me, &scratch)
    };
    let plain = [line("/", "ext4"), line("/tmp", "tmpfs")].concat();
    assert_eq!(read(Some("65534\n"), Some(&plain), 1000), None);
    for overflow in [None, Some(""), Some("65534"), Some("x\n"), Some("065534\n")] {
        assert_eq!(
            read(overflow, Some(&plain), 1000).as_deref(),
            Some("/proc/sys/kernel/overflowuid reads as no id"),
            "{overflow:?}"
        );
    }
    for (overflow, me) in [("0\n", 1000), ("1000\n", 1000)] {
        let named = read(Some(overflow), Some(&plain), me);
        assert!(
            named
                .as_deref()
                .is_some_and(|reason| reason.starts_with("kernel.overflowuid is ")),
            "{named:?}"
        );
    }
    assert_eq!(
        read(Some("65534\n"), None, 1000).as_deref(),
        Some("/proc/self/mountinfo cannot be read")
    );
    let above = fx.temp.to_str().expect("the fixture's path is UTF-8");
    for (point, kind) in [
        ("/", "fuse.fuse-overlayfs"),
        ("/", "fuse"),
        ("/tmp", "fuseblk"),
        (above, "fuse.sshfs"),
    ] {
        let listed = [plain.clone(), line(point, kind)].concat();
        assert_eq!(
            read(Some("65534\n"), Some(&listed), 1000),
            Some(format!("{point} is a mount of the type {kind}")),
            "{point} {kind}"
        );
    }
    let escaped = line("/tmp", "fuse").replace(" /tmp ", " /tm\\160 ");
    let spaced = [plain.clone(), escaped].concat();
    assert_eq!(
        read(Some("65534\n"), Some(&spaced), 1000).as_deref(),
        Some("/tmp is a mount of the type fuse")
    );
    for (point, kind) in [
        ("/", "fusectl"),
        ("/", "xfuse"),
        ("/mnt/elsewhere", "fuse"),
        ("/sys/fs/fuse/connections", "fusectl"),
    ] {
        let listed = [plain.clone(), line(point, kind)].concat();
        assert_eq!(
            read(Some("65534\n"), Some(&listed), 1000),
            None,
            "{point} {kind}"
        );
    }
    let covered = |point: &str, own_tmp: bool| {
        let listed = [plain.clone(), line(point, "fuse")].concat();
        let judged = judged_inside(&fx.tmp, own_tmp);
        refused_inside(Some(b"65534\n"), Some(listed.as_bytes()), 1000, &judged).is_some()
    };
    assert!(
        !covered("/tmp", true),
        "the namespace's own /tmp covers a FUSE mount at the host's"
    );
    assert!(covered("/tmp", false));
    assert!(covered("/", true), "a FUSE root stays below the own /tmp");
    let mapped = line("/tmp", "ext4").replace("rw,relatime", "rw,idmapped");
    assert_eq!(
        served_on_the_way(mapped.as_bytes(), &[Path::new("/tmp")]).as_deref(),
        Some("/tmp is an ID-mapped mount")
    );
}

fn left_in_tmp(fx: &Fixture) -> std::path::PathBuf {
    fx.temp.join("left-in-tmp")
}

fn host_tmp_takes_a_worktree() -> Result<(), String> {
    let initial = fs::read_to_string("/proc/self/uid_map")
        .is_ok_and(|map| map.split_whitespace().eq(["0", "0", "4294967295"]));
    if cfg!(target_os = "linux") && !initial {
        return Err("the test runs under another id map than the initial one".to_owned());
    }
    if cfg!(target_os = "linux") {
        let mounts = fs::read("/proc/self/mountinfo")
            .map_err(|error| format!("/proc/self/mountinfo cannot be read: {error}"))?;
        if let Some(reason) = served_on_the_way(&mounts, &[Path::new("/tmp")]) {
            return Err(reason);
        }
    }
    takes_a_worktree(Path::new("/tmp"))
}

/// `takes_a_worktree` is `Ok` where the walk of the tool passes `tmp` for the test's user by the
/// entries this helper reads: `tmp` itself, which may be a link, and the directories of its resolved
/// path. A link is taken only where its own text, read from the resolved directory that holds the
/// link, is that resolved path, so no second link stands on the way; every other linked `tmp` is an
/// `Err`, which the case prints as a skip. A directory on the way passes with a group or other write
/// bit where it has the sticky bit, as the tool passes it, and a directory looked up in such a one
/// passes only where the kernel reports one mount id for the two.
fn takes_a_worktree(tmp: &Path) -> Result<(), String> {
    takes_a_worktree_by(tmp, Path::new("/"), mount_of)
}

/// `takes_a_worktree_by` is [`takes_a_worktree`] with `mount` as the mount reader, over the directories
/// of the resolved path from `top` down.
fn takes_a_worktree_by(
    tmp: &Path,
    top: &Path,
    mount: impl Fn(&Path) -> Option<u64>,
) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;

    // SAFETY: `getuid` takes no argument and touches no memory.
    let me = unsafe { libc::getuid() };
    let trusted = |owner: u32| [0, me].contains(&owner);
    let shown = tmp.display();
    let named = fs::symlink_metadata(tmp).map_err(|error| format!("{shown}: {error}"))?;
    if named.is_symlink() && !trusted(named.uid()) {
        return Err(format!("the link {shown} is another user's"));
    }
    let resolved = fs::canonicalize(tmp).map_err(|error| format!("{shown}: {error}"))?;
    if named.is_symlink() {
        let target = fs::read_link(tmp).map_err(|error| format!("{shown}: {error}"))?;
        let holder = tmp.parent().unwrap_or(Path::new("/"));
        let holder = fs::canonicalize(holder).map_err(|error| format!("{shown}: {error}"))?;
        if holder.join(&target) != resolved {
            return Err(format!(
                "the link {shown} names {}, which is not the path {} it resolves to, so a \
                 further link or step stands on the way",
                target.display(),
                resolved.display()
            ));
        }
    }
    let mut route: Vec<&Path> = resolved
        .ancestors()
        .take_while(|at| at.starts_with(top))
        .collect();
    route.reverse();
    let mut sticky: Option<&Path> = None;
    for at in &route {
        let found =
            fs::symlink_metadata(at).map_err(|error| format!("{}: {error}", at.display()))?;
        let shared = found.mode() & 0o022 != 0 && found.mode() & 0o1000 == 0;
        if !found.is_dir() || !trusted(found.uid()) || shared {
            return Err(format!(
                "{} is no directory of id 0 or of the test's user that only its owner can \
                 write, a sticky directory apart",
                at.display()
            ));
        }
        if sticky.is_some_and(|above| other_mount(mount(above), mount(at))) {
            return Err(format!(
                "{} is not shown to stand on the mount of the sticky directory above it",
                at.display()
            ));
        }
        sticky = (found.mode() & 0o022 != 0).then_some(at);
    }
    let probe = resolved.join(format!("kestrike-probe-{}", std::process::id()));
    DirBuilder::new()
        .mode(0o700)
        .create(&probe)
        .and_then(|()| fs::remove_dir(&probe))
        .map_err(|error| format!("the test's user makes no directory in {shown}: {error}"))
}

/// A link whose text is the directory's resolved path, or its name beside the link, is judged by that
/// directory: where the directory is taken, both links are. A link whose text reaches the directory
/// through a second link, absolute or relative, is an `Err` that names the link's text: the helper
/// reads no entry between the link and the resolved directories.
#[test]
fn a_linked_tmp_is_taken_only_where_the_link_names_the_resolved_path() {
    let fx = Fixture::checking();
    let real = fs::canonicalize(&fx.tmp).expect("the scratch directory resolves");
    let base = real.parent().expect("the scratch directory has a parent");
    let name = real.file_name().expect("the scratch directory has a name");
    let (direct, stepped, hop, chained, relative) = (
        base.join("direct"),
        base.join("stepped"),
        base.join("hop"),
        base.join("chained"),
        base.join("relative"),
    );
    symlink(&real, &direct).expect("the link is made");
    symlink(name, &stepped).expect("the link is made");
    symlink(base, &hop).expect("the link is made");
    symlink(hop.join(name), &chained).expect("the link is made");
    symlink(Path::new("hop").join(name), &relative).expect("the link is made");
    let further = |taken: Result<(), String>| {
        taken.is_err_and(|reason| reason.ends_with("so a further link or step stands on the way"))
    };
    match takes_a_worktree(&real) {
        Ok(()) => {
            for link in [&direct, &stepped] {
                assert_eq!(takes_a_worktree(link), Ok(()), "{}", link.display());
            }
        }
        Err(reason) => eprintln!(
            "skipped: the fixture's scratch directory is not taken, so no link to it is: {reason}"
        ),
    }
    for link in [&direct, &stepped] {
        assert!(!further(takes_a_worktree(link)), "{}", link.display());
    }
    for link in [&chained, &relative] {
        assert_eq!(
            fs::canonicalize(link).expect("the link resolves"),
            real,
            "{}",
            link.display()
        );
        assert!(further(takes_a_worktree(link)), "{}", link.display());
    }
}

/// The premise refuses a directory that the tool refuses for its mount: one in a sticky directory
/// that others can write, where the two read two mount ids or the kernel reports none for one of them.
/// The ids are planted and no mount is made. The case makes its directories in a scratch directory of its
/// own, which the scratch helper has checked, and no answer of the premise skips it. The premise starts
/// at that directory, since a user namespace can show `/` as another account's. A premise that
/// judges owner and mode alone takes the directory in each row. One that refuses only a greater id
/// below, asks for the write bit of others or compares the last directory alone takes it in the row of
/// mode 1770.
#[test]
fn a_tmp_on_another_mount_below_a_sticky_directory_takes_no_worktree() {
    let scratch = Scratch::within(scratch_root(), "premise-crossing");
    let sticky = scratch.0.join("sticky");
    let (level, deep) = (sticky.join("level"), sticky.join("level/deep"));
    directory(&deep, 0o700);
    let refused = Err(format!(
        "{} is not shown to stand on the mount of the sticky directory above it",
        level.display()
    ));
    for (tmp, mode, above, below) in [
        (&level, 0o1777, Some(7), Some(8)),
        (&deep, 0o1770, Some(8), Some(7)),
        (&level, 0o1777, None, Some(7)),
        (&level, 0o1777, Some(7), None),
        (&level, 0o1777, None, None),
    ] {
        fs::set_permissions(&sticky, fs::Permissions::from_mode(mode)).expect("the mode is set");
        let planted = |at: &Path| match at {
            at if at == sticky => above,
            at if at == level => below,
            _ => Some(1),
        };
        let taken = takes_a_worktree_by(tmp, &scratch.0, planted);
        assert_eq!(taken, refused, "{above:?} {below:?}");
    }
}

#[test]
fn an_empty_or_unset_tmpdir_puts_the_worktree_under_tmp() {
    let mut fx = Fixture::checking();
    let head = reporting(&fx);
    let input = Fixture::input(&[(&head, &fx.base)]);
    for set in [true, false] {
        fx.clear();
        if set {
            fx.set("TMPDIR", "");
        } else {
            fx.unset("TMPDIR");
        }
        match host_tmp_takes_a_worktree() {
            Ok(()) => {
                let run = fx.push(&[(&head, &fx.base)]);
                assert_eq!(run.code, Some(0), "{set}: {}", run.stderr);
                let where_ =
                    fs::read_to_string(fx.logged(".where")).expect("the check logs its directory");
                in_worktree(&where_, Path::new("/tmp"));
                assert_eq!(fx.worktrees(), 1, "{set}");
            }
            Err(reason) => eprintln!("skipped: the host's /tmp is not used: {reason}"),
        }
        fx.clear();
        if !cfg!(target_os = "linux") {
            continue;
        }
        if let Some(mut tool) = unshared(&fx, true) {
            let run = finished(spawn_with_input(&mut tool, &input));
            assert_eq!(run.code, Some(0), "{set}: {}", run.stderr);
            let where_ =
                fs::read_to_string(fx.logged(".where")).expect("the check logs its directory");
            placed(&where_, Path::new("/tmp"));
            let left = fs::read_to_string(left_in_tmp(&fx)).expect("the namespace lists its /tmp");
            assert_eq!(
                left, "",
                "{set}: the tool left entries in the namespace's /tmp"
            );
            fs::remove_file(left_in_tmp(&fx)).expect("the listing is removed");
            assert_eq!(fx.worktrees(), 1, "{set}");
        }
    }
}

#[test]
fn a_tmp_that_reads_as_another_id_is_refused_with_the_id_and_a_private_directory_proposed() {
    use std::os::unix::fs::MetadataExt;

    let mut fx = Fixture::checking();
    let head = reporting(&fx);
    fx.unset("TMPDIR");
    let overflow = fs::read_to_string("/proc/sys/kernel/overflowuid").unwrap_or_default();
    let overflow = overflow.trim_end();
    // SAFETY: `getuid` takes no argument and touches no memory.
    let me = unsafe { libc::getuid() };
    let foreign = fs::metadata("/tmp").is_ok_and(|found| found.uid() != me);
    if !foreign || overflow.is_empty() || ["0", me.to_string().as_str()].contains(&overflow) {
        eprintln!(
            "skipped: the host's /tmp is the test's user's own, or the overflow id is unread or \
             reads as root or that user"
        );
        return;
    }
    let Some(mut tool) = unshared(&fx, false) else {
        return;
    };
    let run = finished(spawn_with_input(
        &mut tool,
        Fixture::input(&[(&head, &fx.base)]),
    ));
    assert_eq!(run.code, Some(2), "{}", run.stderr);
    assert_eq!(
        run.stderr,
        format!(
            "pre-push: the scratch directory /tmp reads as owned by the user id {overflow}, \
             which is neither your id nor one the tool takes for root's; set TMPDIR to a private \
             directory, one that you own and only you can write\n"
        )
    );
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    let private = fx.tmp.clone();
    fx.set("TMPDIR", private.clone());
    let mut tool = unshared(&fx, false).expect("the namespace starts a second time");
    let run = finished(spawn_with_input(
        &mut tool,
        Fixture::input(&[(&head, &fx.base)]),
    ));
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    let where_ = fs::read_to_string(fx.logged(".where")).expect("the check logs its directory");
    in_worktree(&where_, &private);
}

#[test]
fn a_check_that_cannot_start_exits_1_after_the_worktree_is_removed() {
    let mut fx = Fixture::checking();
    let head = fx.commit(&SELECTED);
    let bare = fx.temp.join("git-only");
    directory(&bare, 0o755);
    symlink(which("git"), bare.join("git")).expect("the link is made");
    fx.set("PATH", bare.clone());
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(
        run.stderr
            .ends_with("pre-push-checks: bash: No such file or directory (os error 2)\n"),
        "{}",
        run.stderr
    );
    assert!(!run.stderr.contains("failed:"), "{}", run.stderr);
    assert_eq!(fx.worktrees(), 1);
    assert!(fx.left().is_empty(), "{:?}", fx.left());
}

/// A `git worktree add` that registers the worktree and exits 0 after writing a byte outside UTF-8 to its
/// standard output is refused: the tool runs no check, removes the worktree and exits 2 with a
/// `pre-push: git worktree add` line.
#[test]
fn a_worktree_add_whose_output_is_not_utf8_exits_2_before_any_check() {
    let fx = Fixture::checking();
    let head = fx.commit(&SELECTED);
    let git = which("git");
    executable(
        &fx.bin.join("git"),
        &format!(
            "#!/bin/sh
\
             if [ \"$3 $4\" = 'worktree add' ]; then \"{git}\" \"$@\" || exit; printf '\\377'; exit 0; fi\n\
             exec \"{git}\" \"$@\"\n",
            git = git.display()
        ),
    );
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(2), "{}", run.stderr);
    let last = run
        .stderr
        .lines()
        .last()
        .expect("the tool prints the refusal");
    assert!(
        last.starts_with("pre-push: git -c core.sparseCheckout=false worktree add"),
        "{}",
        run.stderr
    );
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    assert_eq!(fx.worktrees(), 1);
    assert!(fx.left().is_empty(), "{:?}", fx.left());
}

#[test]
fn a_failed_worktree_add_exits_2_after_the_directory_is_removed() {
    let fx = Fixture::checking();
    let head = fx.commit(&SELECTED);
    fx.wrap_git_around(
        "if [ \"$3 $4\" = 'worktree add' ]; then echo 'fatal: refused by the stand-in' >&2; exit 128; fi",
    );
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(2), "{}", run.stderr);
    let last = run
        .stderr
        .lines()
        .last()
        .expect("the tool prints the failure");
    assert!(
        last.starts_with("pre-push: git -c core.sparseCheckout=false worktree add")
            && last.ends_with("fatal: refused by the stand-in"),
        "{}",
        run.stderr
    );
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    assert_eq!(fx.worktrees(), 1);
    assert!(fx.left().is_empty(), "{:?}", fx.left());
}

/// A `git worktree remove` that Git runs and refuses is named by its line, the worktree stays registered,
/// and the checks decide the exit, as the script's removal did.
#[test]
fn a_failed_worktree_removal_is_named_and_the_checks_decide_the_exit() {
    let fx = Fixture::checking();
    let head = fx.commit(&SELECTED);
    fx.wrap_git_around(
        "if [ \"$1 $2\" = 'worktree remove' ]; then echo 'error: kept by the stand-in' >&2; exit 1; fi",
    );
    let prefix = format!(
        "pre-push: could not remove worktree {}/kestrike-pre-push-",
        fx.top.join("target/pre-push.d").display()
    );
    let mut registrations = 1;
    for code in [0, 1] {
        let run = fx.push_with(&[(&head, &fx.base)], &[("chaos-validate-contract", code)]);
        assert_eq!(run.code, Some(code), "{}", run.stderr);
        let named: Vec<&str> = run
            .stderr
            .lines()
            .filter(|line| line.starts_with(&prefix))
            .collect();
        let trees = 2 + usize::from(code == 0);
        assert_eq!(named.len(), trees, "{}", run.stderr);
        registrations += trees;
        assert!(
            named[0].ends_with(": error: kept by the stand-in"),
            "{}",
            run.stderr
        );
        assert!(fx.left().is_empty(), "{:?}", fx.left());
        assert_eq!(
            fx.worktrees(),
            registrations,
            "the refused worktree stays registered"
        );
    }
    fs::remove_file(fx.bin.join("git")).expect("the wrapper is removed");
    fx.git(&["worktree", "prune"]);
    assert_eq!(fx.worktrees(), 1);
}

/// The tool gets the writing end of a pipe as its standard error once a poll shows the pipe without a
/// reader, so each write of the tool fails: a child that another test thread forks holds a copy of the
/// reading end until its `execve`, and a write inside that time succeeds.
#[cfg(target_os = "linux")]
#[test]
fn a_failed_write_to_standard_error_exits_120_before_any_check() {
    use std::io::Write;

    let fx = Fixture::checking();
    let head = fx.commit(&SELECTED);
    let unread = crate::model_links::runs::unread(
        std::io::pipe().expect("the pipe is made"),
        "a_failed_write_to_standard_error_exits_120_before_any_check",
        crate::model_links::runs::UNREAD_WITHIN,
    );
    let mut child = fx
        .tool()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(unread)
        .spawn()
        .expect("the tool starts");
    child
        .stdin
        .take()
        .expect("standard input is piped")
        .write_all(Fixture::input(&[(&head, &fx.base)]).as_bytes())
        .expect("the ref lines are written");
    let status = finished(child.into());
    assert_eq!(status.code, Some(120));
    assert_eq!(status.stdout, "");
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    assert_eq!(fx.worktrees(), 1);
    assert!(fx.left().is_empty(), "{:?}", fx.left());
}

#[test]
fn a_failed_read_of_standard_input_exits_1() {
    let fx = Fixture::checking();
    let mut command = fx.tool();
    command
        .stdin(File::open(&fx.repo).expect("the directory opens"))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let output = finished(command.spawn().expect("the tool starts").into());
    assert_eq!(output.code, Some(1));
    assert_eq!(
        output.stderr,
        "pre-push-checks: standard input: Is a directory (os error 21)\n"
    );
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
}

#[test]
fn a_git_that_cannot_start_exits_1_before_any_check() {
    let fx = Fixture::checking();
    let head = fx.commit(&SELECTED);
    let empty = fx.temp.join("empty");
    directory(&empty, 0o755);
    for ignored in [false, true] {
        let mut command = fx.tool();
        if ignored {
            ignoring_sigchld(&mut command);
        }
        command.env("PATH", &empty);
        let run = finished(spawn_with_input(
            &mut command,
            Fixture::input(&[(&head, &fx.base)]),
        ));
        assert_eq!(run.code, Some(1), "{ignored}: {}", run.stderr);
        assert_eq!(
            run.stderr, "pre-push-checks: git: No such file or directory (os error 2)\n",
            "{ignored}"
        );
        assert!(fx.ran().is_empty(), "{:?}", fx.ran());
        assert!(fx.left().is_empty(), "{:?}", fx.left());
    }
}

/// The judges' Cargo row, one of the checks, runs on Linux alone, so the case does too.
#[cfg(target_os = "linux")]
#[test]
fn a_tool_started_with_sigchld_ignored_reads_each_child_s_status() {
    let fx = Fixture::checking();
    let head = fx.commit(&SELECTED);
    for code in [0, 1] {
        fx.clear();
        let mut command = fx.tool();
        ignoring_sigchld(&mut command);
        command.env("STUB_CHAOS_VALIDATE_CONTRACT", code.to_string());
        let run = finished(spawn_with_input(
            &mut command,
            Fixture::input(&[(&head, &fx.base)]),
        ));
        assert_eq!(run.code, Some(code), "{}", run.stderr);
        let error = format!(
            "{}: tip {}: incomplete validator output or unexpected exit Some(1)",
            contract_command(),
            &head[..12]
        );
        assert_eq!(run.failures(), &[error][..usize::from(code == 1)]);
        let mut expected = vec![CONTRACT_CHECK];
        if code == 0 {
            expected.push(CONTRACT_CHECK);
        }
        expected.extend([JUDGES_RUN; 2]);
        assert_eq!(fx.ran(), expected);
        assert_eq!(fx.worktrees(), 1);
        assert!(fx.left().is_empty(), "{:?}", fx.left());
    }
}

/// `pushed_past_git` pushes [`SELECTED`] with a `git` wrapper as the only `git` on `PATH`. The
/// wrapper runs Git and then the shell text `after`, in which `$0` is the wrapper's own path and
/// `$1 $2` are Git's first two arguments; a wrapper that removes itself leaves each later start
/// of `git` with no program.
#[cfg(target_os = "linux")]
fn pushed_past_git(after: &str) -> (Fixture, super::push::Run) {
    let mut fx = Fixture::checking();
    let head = fx.commit(&SELECTED);
    let tools = fx.temp.join("tools");
    let linked = fx.temp.join("git-dir");
    for dir in [&tools, &linked] {
        directory(dir, 0o755);
    }
    for program in [
        "bash", "cat", "cut", "env", "grep", "head", "ls", "mv", "rm", "sed", "sleep", "tr",
    ] {
        symlink(which(program), tools.join(program)).expect("the link is made");
    }
    executable(
        &linked.join("git"),
        &format!(
            "#!/bin/sh\n\"{git}\" \"$@\"\nstatus=$?\n{after}\nexit \"$status\"\n",
            git = which("git").display()
        ),
    );
    let path = fx
        .env
        .iter()
        .find(|(key, _)| key == "PATH")
        .map(|(_, value)| value.clone())
        .expect("the fixture sets PATH");
    let mut searched = fx.bin.clone().into_os_string();
    for dir in [&tools, &linked] {
        searched.push(":");
        searched.push(dir);
    }
    fx.set("PATH", searched);
    let run = fx.push(&[(&head, &fx.base)]);
    fx.set("PATH", path);
    (fx, run)
}

/// `unremoved` asserts that `run` exits 1 with no failed check and ends in the line that names
/// the tip's worktree and the `git` that could not start, and that the worktree stays registered
/// with its directory removed.
#[cfg(target_os = "linux")]
fn unremoved(fx: &Fixture, run: &super::push::Run) {
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    let named = format!(
        "pre-push: could not remove worktree {}/kestrike-pre-push-",
        fx.top.join("target/pre-push.d").display()
    );
    let last = run
        .stderr
        .lines()
        .last()
        .expect("the tool prints the failure");
    assert!(
        last.starts_with(&named) && last.ends_with(": git: No such file or directory (os error 2)"),
        "{}",
        run.stderr
    );
    assert!(!run.stderr.contains("failed:"), "{}", run.stderr);
    assert!(fx.left().is_empty(), "{:?}", fx.left());
    assert_eq!(fx.worktrees(), 2, "the worktree stays registered");
    fx.git(&["worktree", "prune"]);
    assert_eq!(fx.worktrees(), 1);
}

/// The second `git worktree remove` of the push is the judges' base arm's, the last one ahead of
/// the tip's. The judges' Cargo row runs on Linux alone, so the case does too.
#[cfg(target_os = "linux")]
#[test]
fn a_git_that_cannot_start_for_the_removal_exits_1_after_passing_checks() {
    let (fx, run) = pushed_past_git(
        "if [ \"$1 $2\" = 'worktree remove' ]; then\n\
         \x20 if [ -e \"$0.once\" ]; then rm -f \"$0\"; else : > \"$0.once\"; fi\n\
         fi",
    );
    assert_eq!(
        fx.ran(),
        [CONTRACT_CHECK, CONTRACT_CHECK, JUDGES_RUN, JUDGES_RUN]
    );
    for arm in [contract_command(), JUDGES_RUN.to_owned()] {
        let compared = format!("{arm}: refs/heads/x: remote base {}: ", &fx.base[..12]);
        assert!(run.stderr.contains(&compared), "{}", run.stderr);
    }
    unremoved(&fx, &run);
}

/// The base checkout is the next Git command after `git merge-base --is-ancestor`.
#[cfg(target_os = "linux")]
#[test]
fn a_git_that_cannot_start_for_the_base_checkout_exits_1_and_names_the_tip_s_worktree() {
    let (fx, run) =
        pushed_past_git("if [ \"$1 $2\" = 'merge-base --is-ancestor' ]; then rm -f \"$0\"; fi");
    assert_eq!(fx.ran(), [CONTRACT_CHECK]);
    unremoved(&fx, &run);
}

/// `git merge-base --is-ancestor` is the first Git command behind the tip's check, ahead of which the
/// tool's comparison of the worktree with its commit lists the commit's tree. When its
/// start fails, the tool names the tip's worktree, then the failed start.
#[cfg(target_os = "linux")]
#[test]
fn a_git_that_cannot_start_for_the_history_read_exits_1_and_names_the_tip_s_worktree() {
    let (fx, mut run) = pushed_past_git(
        "case \" $* \" in\n\
         *' worktree add '*) : > \"$0.added\" ;;\n\
         *' ls-tree -r '*) if [ -e \"$0.added\" ]; then rm -f \"$0\"; fi ;;\n\
         esac",
    );
    assert_eq!(fx.ran(), [CONTRACT_CHECK]);
    let fault = "pre-push-checks: git: No such file or directory (os error 2)\n";
    assert!(run.stderr.ends_with(fault), "{}", run.stderr);
    run.stderr.truncate(run.stderr.len() - fault.len());
    unremoved(&fx, &run);
}

/// A `git worktree add` that ends after registering a locked worktree whose directory lacks its `.git`
/// file leaves the registration standing: the removal names the worktree it could not remove, the exit is
/// the add's 2, and the locked entry stays registered until `git worktree unlock` and then
/// `git worktree prune`, or a doubly forced `git worktree remove`, clears it.
#[test]
fn a_half_linked_locked_worktree_stays_registered_after_a_failed_add() {
    let fx = Fixture::checking();
    let head = fx.commit(&SELECTED);
    executable(
        &fx.bin.join("git"),
        &format!(
            "#!/bin/sh\nif [ \"$3 $4\" = 'worktree add' ]; then\n  shift 4\n  \"{git}\" worktree add --lock \"$@\" || exit\n  rm -f \"$3/.git\"\n  exit 128\nfi\nexec \"{git}\" \"$@\"\n",
            git = which("git").display()
        ),
    );
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(2), "{}", run.stderr);
    let prefix = format!(
        "pre-push: could not remove worktree {}/kestrike-pre-push-",
        fx.top.join("target/pre-push.d").display()
    );
    assert!(
        run.stderr.lines().any(|line| line.starts_with(&prefix)),
        "{}",
        run.stderr
    );
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    fs::remove_file(fx.bin.join("git")).expect("the wrapper is removed");
    assert_eq!(fx.worktrees(), 2);
    let listed = fx.git(&["worktree", "list", "--porcelain"]);
    let half_linked = listed
        .lines()
        .filter_map(|line| line.strip_prefix("worktree "))
        .nth(1)
        .expect("the half-linked worktree is listed");
    fx.git(&["worktree", "unlock", half_linked]);
    fx.git(&["worktree", "prune"]);
    assert_eq!(fx.worktrees(), 1);
}

/// A `git worktree add` stopped before it writes the worktree's `gitdir` file can leave an entry under the
/// common `.git/worktrees` directory that holds only its `locked` file: Git lists no such worktree, the
/// removal names a tree Git does not know, the exit is the add's 2, and the entry stays for its owner to
/// delete.
#[test]
fn a_locked_only_entry_left_by_a_failed_add_stays_and_is_not_listed() {
    let fx = Fixture::checking();
    let head = fx.commit(&SELECTED);
    executable(
        &fx.bin.join("git"),
        &format!(
            "#!/bin/sh\nif [ \"$3 $4\" = 'worktree add' ]; then\n\
             \x20 entry=\"$(\"{git}\" rev-parse --git-common-dir)/worktrees/$(basename \"$7\")\"\n\
             \x20 mkdir -p \"$entry\" && : > \"$entry/locked\" || exit\n\
             \x20 printf '%s\\n' \"$entry\" > \"$STUB_LOG.entry\"\n\
             \x20 exit 128\n\
             fi\nexec \"{git}\" \"$@\"\n",
            git = which("git").display()
        ),
    );
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(2), "{}", run.stderr);
    let prefix = format!(
        "pre-push: could not remove worktree {}/kestrike-pre-push-",
        fx.top.join("target/pre-push.d").display()
    );
    assert!(
        run.stderr.lines().any(|line| line.starts_with(&prefix)),
        "{}",
        run.stderr
    );
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    fs::remove_file(fx.bin.join("git")).expect("the wrapper is removed");
    assert_eq!(fx.worktrees(), 1);
    let entry = fs::read_to_string(fx.logged(".entry")).expect("the stand-in names its entry");
    let entry = fx.repo.join(entry.trim_end());
    let held: Vec<_> = fs::read_dir(&entry)
        .expect("the entry stays")
        .map(|item| item.expect("the entry reads").file_name())
        .collect();
    assert_eq!(held, ["locked"]);
    fs::remove_dir_all(&entry).expect("the entry is deleted");
    assert!(fx.left().is_empty(), "{:?}", fx.left());
}

/// A ref field holding a NUL byte is no full object id: the tool refuses the line as malformed, the byte
/// shown as `\x00`, and exits 2.
#[test]
fn a_nul_byte_in_a_ref_field_exits_2() {
    let fx = Fixture::checking();
    let run = finished(fx.start(&format!("refs/heads/x a\0b refs/heads/x {}\n", fx.base)));
    assert_eq!(run.code, Some(2), "{}", run.stderr);
    assert_eq!(
        run.stderr,
        format!(
            "pre-push: malformed ref line: 'refs/heads/x a\\x00b refs/heads/x {}'\n",
            fx.base
        )
    );
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
}

/// `ignoring_sigchld` starts `command` with SIGCHLD ignored, set in the child just before `exec`.
fn ignoring_sigchld(command: &mut std::process::Command) {
    // SAFETY: the closure calls `signal`, which is async-signal-safe, and reads `errno` through
    // `last_os_error`; it allocates nothing and takes no lock.
    unsafe {
        command.pre_exec(|| {
            if libc::signal(libc::SIGCHLD, libc::SIG_IGN) == libc::SIG_ERR {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

/// `tree_line` holds when `line` names a worktree directory under `parent` and ends with `ending`.
fn tree_line(line: &str, parent: &Path, ending: &str) -> bool {
    line.strip_prefix(&format!(
        "pre-push-checks: {}/kestrike-pre-push-",
        parent.display()
    ))
    .is_some_and(|rest| rest.ends_with(ending))
}

#[test]
fn a_tmpdir_that_names_a_missing_directory_exits_1() {
    let mut fx = Fixture::checking();
    let head = fx.commit(&[(VERUS_PACKAGE, "// edited\n")]);
    let missing = fx.temp.join("missing");
    let walked = fs::canonicalize(&fx.temp)
        .expect("the fixture's directory resolves")
        .join("missing");
    fx.set("TMPDIR", missing.clone());
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    let last = run
        .stderr
        .lines()
        .last()
        .expect("the tool prints the failure");
    assert_eq!(last, missing_line(&missing, &walked, "does not exist"));
    assert!(!run.reconciled(&head), "{}", run.stderr);
    assert_eq!(fx.worktrees(), 1);
    assert!(!missing.exists());
}

fn missing_line(parent: &Path, at: &Path, found: &str) -> String {
    format!(
        "pre-push-checks: the scratch directory {} names no directory: {} {found}",
        parent.display(),
        at.display()
    )
}

/// A missing ancestor of `TMPDIR` ends the push before the check starts.
#[test]
fn a_scratch_path_through_an_absent_directory_ends_the_push_and_makes_no_directory() {
    let mut fx = Fixture::checking();
    let head = reporting(&fx);
    let gone = fx.temp.join("gone");
    let walked = fs::canonicalize(&fx.temp)
        .expect("the fixture's directory resolves")
        .join("gone");
    let parent = gone.join("tmp");
    fx.set("TMPDIR", parent.clone());
    let trace = fx.temp.join("trace");
    fx.set("GIT_TRACE", trace.clone());
    fx.wrap_git_around(&format!(
        "{WHERE}\nif [ \"$3 $4\" = 'worktree add' ]; then printf 'add\\n' >> \"$STUB_LOG.git\"; fi"
    ));
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(trace.exists(), "no Git command started");
    fs::remove_file(&trace).expect("the trace is removed");
    fx.unset("GIT_TRACE");
    assert_eq!(
        run.stderr.lines().last(),
        Some(missing_line(&parent, &walked, "does not exist").as_str()),
        "{}",
        run.stderr
    );
    assert!(!run.reconciled(&head), "{}", run.stderr);
    assert!(!fx.logged(".git").exists(), "a worktree was added");
    assert!(!gone.exists(), "a directory was made");
    for directory in [&gone, &parent] {
        DirBuilder::new()
            .mode(0o700)
            .create(directory)
            .expect("the directory is made");
    }
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(run.reconciled(&head), "{}", run.stderr);
    assert_eq!(
        fs::read_to_string(fx.logged(".git")).expect("the wrapper logs the add"),
        "add\n"
    );
    let where_ = fs::read_to_string(fx.logged(".where")).expect("the check logs its directory");
    in_worktree(&where_, &parent);
}

/// The refusal of the scratch directory `parent` for its write bits.
fn writable_line(parent: &Path) -> String {
    format!(
        "pre-push: the scratch directory {} is writable by its group or by other users and has no sticky \
         bit; set TMPDIR to a directory that you own and only you can write\n",
        parent.display()
    )
}

/// `unread` runs the tool with a standard input that stays open and empty until the tool has exited, so
/// a tool that waits for its input runs into the fixture's limit and fails the case.
fn unread(fx: &Fixture) -> super::push::Run {
    let mut child = fx
        .tool()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the tool starts");
    let held = child.stdin.take();
    let run = finished(child.into());
    drop(held);
    run
}

/// A `TMPDIR` whose mode gives its group or every user write access without the sticky bit ends the push
/// with exit 2 and the sentence that names it before the tool reads its standard input, so whatever the
/// push would plan: the tool starts no Git command, runs no check and makes nothing under it. The same
/// directory with the sticky bit, or with neither write bit, is the control: the tool traces Git commands
/// and runs the check in a worktree under it.
#[test]
fn a_scratch_parent_others_can_write_is_refused_unless_it_is_sticky() {
    let mut fx = Fixture::checking();
    let head = reporting(&fx);
    let parent = fx.tmp.clone();
    let trace = fx.temp.join("trace");
    let mode = |mode: u32| {
        fs::set_permissions(&parent, fs::Permissions::from_mode(mode)).expect("the mode is set");
    };
    for (refused, accepted) in [(0o777, 0o1777), (0o770, 0o1770), (0o702, 0o1702)]
        .into_iter()
        .chain([(0o777, 0o755), (0o770, 0o750), (0o702, 0o700)])
    {
        mode(refused);
        fx.set("GIT_TRACE", trace.clone());
        let run = unread(&fx);
        assert_eq!(run.code, Some(2), "{refused:o}: {}", run.stderr);
        assert_eq!(run.stderr, writable_line(&parent), "{refused:o}");
        assert!(run.stdout.is_empty(), "{refused:o}: {}", run.stdout);
        assert!(!trace.exists(), "{refused:o}: a Git command started");
        assert!(fx.ran().is_empty(), "{refused:o}: {:?}", fx.ran());
        assert!(fx.left().is_empty(), "{refused:o}: {:?}", fx.left());
        mode(accepted);
        let run = fx.push(&[(&head, &fx.base)]);
        assert_eq!(run.code, Some(0), "{accepted:o}: {}", run.stderr);
        assert!(trace.exists(), "{accepted:o}: no Git command started");
        fs::remove_file(&trace).expect("the trace is removed");
        fx.unset("GIT_TRACE");
        let where_ = fs::read_to_string(fx.logged(".where")).expect("the check logs its directory");
        in_worktree(&where_, &parent);
        assert_eq!(fx.worktrees(), 1, "{accepted:o}");
        assert!(fx.left().is_empty(), "{accepted:o}: {:?}", fx.left());
        fx.clear();
    }
}

/// A `TMPDIR` that is a link is judged by the directory it names and shown as given: a link to a
/// directory of mode 0777 is refused by the link's path, and the same link runs the check under its
/// target once the target is the user's alone.
#[test]
fn a_linked_scratch_parent_is_judged_by_its_target_and_named_by_the_link() {
    let mut fx = Fixture::checking();
    let head = reporting(&fx);
    let link = fx.temp.join("linked");
    symlink(&fx.tmp, &link).expect("the link is made");
    fx.set("TMPDIR", link.clone());
    fs::set_permissions(&fx.tmp, fs::Permissions::from_mode(0o777)).expect("the mode is set");
    let run = unread(&fx);
    assert_eq!(run.code, Some(2), "{}", run.stderr);
    assert_eq!(run.stderr, writable_line(&link));
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    fs::set_permissions(&fx.tmp, fs::Permissions::from_mode(0o700)).expect("the mode is set");
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    let where_ = fs::read_to_string(fx.logged(".where")).expect("the check logs its directory");
    in_worktree(&where_, &fx.tmp);
    assert_eq!(fx.worktrees(), 1);
}

#[test]
fn a_scratch_path_through_a_link_on_procfs_is_refused_and_the_directory_s_own_path_runs() {
    use std::os::fd::AsRawFd;

    if !cfg!(target_os = "linux") {
        return;
    }
    let mut fx = Fixture::checking();
    let head = reporting(&fx);
    let open = File::open(&fx.tmp).expect("the directory opens");
    let task = fs::read_link("/proc/self").expect("the link reads");
    let link = format!("/proc/{}/fd/{}", task.display(), open.as_raw_fd());
    let resolved = fs::canonicalize(&fx.tmp).expect("the directory resolves");
    assert_eq!(fs::read_link(&link).expect("the link reads"), resolved);
    fx.set("TMPDIR", link.clone());
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(2), "{}", run.stderr);
    assert_eq!(
        run.stderr,
        format!(
            "pre-push: the scratch directory {link} is reached through the link {link}, which \
             stands on procfs, where the kernel can follow a link to a place its text does not \
             name; set TMPDIR to the directory's own path\n"
        )
    );
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    assert!(fx.left().is_empty(), "{:?}", fx.left());
    fx.set("TMPDIR", fx.tmp.clone());
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    let where_ = fs::read_to_string(fx.logged(".where")).expect("the check logs its directory");
    in_worktree(&where_, &fx.tmp);
    assert_eq!(fx.worktrees(), 1);
}

/// A `TMPDIR` that is the user's alone is refused where a directory its path is reached through gives
/// other users write access without the sticky bit: such a user could put another directory in its
/// place. The sentence names both directories, and the tool starts no Git command. The control is the
/// same `TMPDIR` once the directory above it is the user's alone, which runs the check under it.
#[test]
fn a_private_scratch_parent_under_a_directory_others_can_write_is_refused() {
    let mut fx = Fixture::checking();
    let head = reporting(&fx);
    let above = fx.temp.join("above");
    let parent = above.join("private");
    for directory in [&above, &parent] {
        DirBuilder::new()
            .mode(0o700)
            .create(directory)
            .expect("the directory is made");
    }
    fx.set("TMPDIR", parent.clone());
    let trace = fx.temp.join("trace");
    fx.set("GIT_TRACE", trace.clone());
    fs::set_permissions(&above, fs::Permissions::from_mode(0o777)).expect("the mode is set");
    let walked = fs::canonicalize(&above).expect("the directory above resolves");
    let run = unread(&fx);
    assert_eq!(run.code, Some(2), "{}", run.stderr);
    assert_eq!(
        run.stderr,
        format!(
            "pre-push: the scratch directory {} is reached through {above}, which is writable by its \
             group or by other users and has no sticky bit; clear those write bits of {above} or \
             give it the sticky bit, or set TMPDIR to a private directory that is not reached \
             through it\n",
            parent.display(),
            above = walked.display()
        )
    );
    assert!(!trace.exists(), "a Git command started");
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    fs::set_permissions(&above, fs::Permissions::from_mode(0o700)).expect("the mode is set");
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(trace.exists(), "no Git command started");
    let where_ = fs::read_to_string(fx.logged(".where")).expect("the check logs its directory");
    in_worktree(&where_, &parent);
}

/// The tool reads the scratch parent's status again before it makes a worktree's directory: a parent
/// that gains a write bit for other users during the plan's history read is refused there with exit 2 and
/// the sentence, with no worktree added and no check run. The control is the same push with the parent
/// left as it was, which adds the worktree and runs the check.
#[test]
fn a_scratch_parent_opened_to_others_during_the_plan_is_refused_before_the_worktree() {
    let fx = Fixture::checking();
    let head = reporting(&fx);
    let log_adds =
        "if [ \"$3 $4\" = 'worktree add' ]; then printf 'add\\n' >> \"$STUB_LOG.git\"; fi";
    fx.wrap_git_around(log_adds);
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(run.reconciled(&head), "{}", run.stderr);
    assert_eq!(
        fs::read_to_string(fx.logged(".git")).expect("the wrapper logs the add"),
        "add\n"
    );
    fx.clear();
    fx.wrap_git_around(&format!(
        "if [ \"$1\" = rev-list ]; then chmod 777 \"$TMPDIR\"; fi\n{log_adds}"
    ));
    let run = fx.push(&[(&head, &fx.base)]);
    fs::set_permissions(&fx.tmp, fs::Permissions::from_mode(0o700)).expect("the mode is restored");
    assert_eq!(run.code, Some(2), "{}", run.stderr);
    assert!(
        run.stderr
            .ends_with(&format!("\n{}", writable_line(&fx.tmp))),
        "{}",
        run.stderr
    );
    assert!(!run.reconciled(&head), "{}", run.stderr);
    assert!(!fx.logged(".git").exists(), "a worktree was added");
    fx.clear();
    let second = fx.commit(&[(VERUS_PACKAGE, "// reported again\n")]);
    fx.wrap_git_around(&format!(
        "if [ \"$1 $2\" = 'worktree remove' ]; then chmod 777 \"$TMPDIR\"; fi\n{log_adds}"
    ));
    let run = fx.push(&[(&head, &fx.base), (&second, &head)]);
    fs::set_permissions(&fx.tmp, fs::Permissions::from_mode(0o700)).expect("the mode is restored");
    assert_eq!(run.code, Some(2), "{}", run.stderr);
    assert!(
        run.stderr
            .ends_with(&format!("\n{}", writable_line(&fx.tmp))),
        "{}",
        run.stderr
    );
    assert!(
        run.reconciled(&head) && !run.reconciled(&second),
        "the first tip's checks run and the second tip's do not: {}",
        run.stderr
    );
    assert_eq!(
        fs::read_to_string(fx.logged(".git")).expect("the wrapper logs the add"),
        "add\n"
    );
    fx.clear();
    fx.wrap_git_around(log_adds);
    let run = fx.push(&[(&head, &fx.base), (&second, &head)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(
        fs::read_to_string(fx.logged(".git")).expect("the wrapper logs the adds"),
        "add\nadd\n"
    );
    fs::remove_file(fx.bin.join("git")).expect("the wrapper is removed");
    assert_eq!(fx.worktrees(), 1);
    assert!(fx.left().is_empty(), "{:?}", fx.left());
}

#[test]
fn a_scratch_path_of_the_kernel_s_path_limit_or_more_is_refused_within_a_memory_bound() {
    let mut fx = Fixture::checking();
    let head = reporting(&fx);
    let mut long = fx.temp.clone().into_os_string();
    while long.len() + 2 <= 130_000 {
        long.push("/a");
    }
    fx.set("TMPDIR", long.clone());
    let mut inherited = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `inherited` is writable for one `rlimit`, which `getrlimit` fills.
    assert_eq!(
        unsafe { libc::getrlimit(libc::RLIMIT_AS, &mut inherited) },
        0
    );
    let limit = libc::rlimit {
        rlim_cur: inherited.rlim_cur.min(1 << 30),
        rlim_max: inherited.rlim_max.min(1 << 30),
    };
    let bounded = |fx: &Fixture| {
        let mut tool = fx.tool();
        if !cfg!(target_os = "linux") {
            return tool;
        }
        // SAFETY: The closure runs in the child before `execve`, so it relies on the target libc's
        // `setrlimit` implementation being async-signal-safe. The error path reads `errno` into a
        // value that needs no allocation.
        unsafe {
            tool.pre_exec(move || {
                if libc::setrlimit(libc::RLIMIT_AS, &limit) == 0 {
                    Ok(())
                } else {
                    Err(std::io::Error::last_os_error())
                }
            });
        }
        tool
    };
    let mut held = bounded(&fx)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the tool starts");
    let open = held.stdin.take();
    let run = finished(held.into());
    drop(open);
    assert_eq!(
        run.code,
        Some(1),
        "{}",
        &run.stderr[..run.stderr.len().min(200)]
    );
    let named = std::io::Error::from_raw_os_error(libc::ENAMETOOLONG);
    assert_eq!(
        run.stderr,
        format!("pre-push-checks: {}: {named}\n", Path::new(&long).display())
    );
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    fx.set("TMPDIR", fx.tmp.clone());
    let run = finished(spawn_with_input(
        &mut bounded(&fx),
        Fixture::input(&[(&head, &fx.base)]),
    ));
    assert_eq!(run.code, Some(0), "{}", run.stderr);
}

#[test]
fn a_scratch_path_whose_parent_steps_cancel_through_a_chain_of_relative_links_runs_the_check() {
    let mut fx = Fixture::checking();
    let head = reporting(&fx);
    DirBuilder::new()
        .mode(0o700)
        .create(fx.temp.join("p"))
        .expect("the directory is made");
    let steps = "p/../".repeat(100);
    let name = fx
        .tmp
        .file_name()
        .expect("the scratch directory has a name");
    for link in 0..10 {
        let target = if link == 9 {
            Path::new(&steps).join(name)
        } else {
            Path::new(&steps).join(format!("link-{}", link + 1))
        };
        symlink(target, fx.temp.join(format!("link-{link}"))).expect("the link is made");
    }
    assert_eq!(fx.tmp.parent(), Some(fx.temp.as_path()));
    let chained = fx.temp.join("link-0");
    assert_eq!(
        fs::canonicalize(&chained).expect("the kernel resolves the chain"),
        fs::canonicalize(&fx.tmp).expect("the scratch directory resolves")
    );
    fx.set("TMPDIR", chained);
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    let where_ = fs::read_to_string(fx.logged(".where")).expect("the check logs its directory");
    in_worktree(&where_, &fx.tmp);
    assert_eq!(fx.worktrees(), 1);
    assert!(fx.left().is_empty(), "{:?}", fx.left());
}

#[test]
fn a_tmpdir_that_names_a_file_others_can_write_is_named_as_no_directory() {
    let mut fx = Fixture::checking();
    let head = fx.commit(&[(VERUS_PACKAGE, "// edited\n")]);
    let file = fx.temp.join("file");
    File::create_new(&file).expect("the file is made");
    let walked = fs::canonicalize(&file).expect("the file resolves");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o666)).expect("the mode is set");
    fx.set("TMPDIR", file.clone());
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    let last = run
        .stderr
        .lines()
        .last()
        .expect("the tool prints the failure");
    assert_eq!(last, missing_line(&file, &walked, "is no directory"));
    assert!(!run.reconciled(&head), "{}", run.stderr);
    assert_eq!(fx.worktrees(), 1);
}

/// A `TMPDIR` whose status cannot be read, here one under a directory the user may not search, ends the
/// run with exit 1 and the path's error before the tool reads its standard input and with no Git command
/// started: the tool cannot tell who owns or may write it. The control is the same `TMPDIR` once the
/// directory above it can be searched: the path is then absent, the tool goes on to its Git reads.
#[test]
fn a_scratch_parent_whose_status_cannot_be_read_exits_1_before_the_plan() {
    // SAFETY: `geteuid` takes no arguments and touches no memory.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let mut fx = Fixture::checking();
    let head = fx.commit(&[(VERUS_PACKAGE, "// edited\n")]);
    let closed = fx.temp.join("closed");
    DirBuilder::new()
        .mode(0o700)
        .create(&closed)
        .expect("the directory is made");
    let parent = closed.join("tmp");
    let walked = fs::canonicalize(&closed)
        .expect("the closed directory resolves")
        .join("tmp");
    fx.set("TMPDIR", parent.clone());
    let trace = fx.temp.join("trace");
    fx.set("GIT_TRACE", trace.clone());
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).expect("the mode is set");
    let run = unread(&fx);
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o700)).expect("the mode is restored");
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert_eq!(
        run.stderr,
        format!(
            "pre-push-checks: {}: Permission denied (os error 13)\n",
            walked.display()
        )
    );
    assert!(!trace.exists(), "a Git command started");
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(trace.exists(), "no Git command started");
    let last = run
        .stderr
        .lines()
        .last()
        .expect("the tool prints the failure");
    assert_eq!(last, missing_line(&parent, &walked, "does not exist"));
    assert!(!run.reconciled(&head), "{}", run.stderr);
}

/// A relative `TMPDIR` is made absolute against the tool's working directory, its `..` components kept:
/// Git's `worktree add` gets the absolute path, and the check runs there.
#[test]
fn a_relative_tmpdir_is_read_against_the_working_directory() {
    let mut fx = Fixture::checking();
    let head = reporting(&fx);
    let parent = fx.temp.join("relative");
    DirBuilder::new()
        .mode(0o700)
        .create(&parent)
        .expect("the parent is made");
    let started = fx.repo.join("sub");
    directory(&started, 0o755);
    let started = fs::canonicalize(&started).expect("the working directory resolves");
    fx.set("TMPDIR", "../../relative");
    fx.wrap_git_around(&format!(
        "{WHERE}\nif [ \"$3 $4\" = 'worktree add' ]; then printf '%s\\n' \"$7\" >> \"$STUB_LOG.git\"; fi"
    ));
    let run = finished(fx.start_in(&started, &Fixture::input(&[(&head, &fx.base)]), &[]));
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    let added = fs::read_to_string(fx.logged(".git")).expect("the wrapper logs the add");
    assert!(
        added.starts_with(&format!(
            "{}/../../relative/kestrike-pre-push-",
            started.display()
        )),
        "{added}"
    );
    let where_ = fs::read_to_string(fx.logged(".where")).expect("the check logs its directory");
    in_worktree(&where_, &parent);
    assert_eq!(fx.worktrees(), 1);
}

/// A check that passes but leaves a directory the removal cannot empty, a nonempty directory of mode 0500,
/// makes the final removal of the worktree's directory fail: the tool prints the directory and the error
/// and exits 1. The judges' Cargo row, one of the checks, runs on Linux alone, so the case does too.
#[cfg(target_os = "linux")]
#[test]
fn a_worktree_directory_that_cannot_be_removed_exits_1() {
    // SAFETY: `geteuid` takes no arguments and touches no memory.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let fx = Fixture::checking();
    let head = fx.commit(&[
        SELECTED[0],
        SELECTED[1],
        (VALIDATOR, &format!("# locked\n{STUB}")),
    ]);
    let run = fx.push(&[(&head, &fx.base)]);
    let rows = fx.top.join("target/pre-push.d");
    let left: Vec<std::path::PathBuf> = fs::read_dir(&rows)
        .expect("the rows' directory lists")
        .map(|entry| entry.expect("the rows' directory lists").path())
        .collect();
    for tree in &left {
        let locked = tree.join("locked");
        if locked.exists() {
            fs::set_permissions(&locked, fs::Permissions::from_mode(0o700))
                .expect("the mode is restored");
        }
    }
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    let last = run
        .stderr
        .lines()
        .last()
        .expect("the tool prints the failure");
    assert!(
        tree_line(last, &rows, ": Permission denied (os error 13)"),
        "{}",
        run.stderr
    );
    assert!(!run.stderr.contains("failed:"), "{}", run.stderr);
    assert_eq!(
        fx.ran(),
        [CONTRACT_CHECK, CONTRACT_CHECK, JUDGES_RUN, JUDGES_RUN]
    );
    assert_eq!(left.len(), 1, "{left:?}");
    fx.git(&["worktree", "prune"]);
}

/// Ref lines that hold bytes outside UTF-8 read each such byte as a surrogate: a malformed line is refused
/// with the byte as `\udcff`, and a four-field line whose ref name holds one is planned as any other.
/// The judges' Cargo row, one of the planned checks, runs on Linux alone, so the case does too.
#[cfg(target_os = "linux")]
#[test]
fn bytes_outside_utf8_on_standard_input_read_as_surrogates() {
    let fx = Fixture::checking();
    let run = finished(spawn_with_input(&mut fx.tool(), b"ref\xff\n"));
    assert_eq!(run.code, Some(2), "{}", run.stderr);
    assert_eq!(run.stderr, "pre-push: malformed ref line: 'ref\\udcff'\n");
    let head = fx.commit(&SELECTED);
    let mut line = b"refs/heads/\xff ".to_vec();
    line.extend(format!("{head} refs/heads/x {}\n", fx.base).as_bytes());
    let run = finished(spawn_with_input(&mut fx.tool(), line));
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(
        fx.ran(),
        [CONTRACT_CHECK, CONTRACT_CHECK, JUDGES_RUN, JUDGES_RUN]
    );
}

/// A removal that Git refuses with an interior CRLF and a lone CR in its error prints each as one line
/// feed.
#[test]
fn a_refused_removal_s_carriage_returns_read_as_line_feeds() {
    let fx = Fixture::checking();
    let head = fx.commit(&SELECTED);
    fx.wrap_git_around(
        "if [ \"$1 $2\" = 'worktree remove' ]; then printf 'error: kept\\r\\nby the\\rstand-in\\r\\n' >&2; exit 1; fi",
    );
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(
        run.stderr.ends_with(": error: kept\nby the\nstand-in\n"),
        "{:?}",
        run.stderr
    );
    assert!(!run.stderr.contains('\r'), "{:?}", run.stderr);
    fs::remove_file(fx.bin.join("git")).expect("the wrapper is removed");
    fx.git(&["worktree", "prune"]);
    assert_eq!(fx.worktrees(), 1);
}

/// A `git worktree add` that exits nonzero, after which Git cannot start for the removal, exits 1: the
/// removal's line comes first and the add's refusal last.
#[test]
fn a_failed_add_beside_a_removal_whose_git_cannot_start_exits_1() {
    let fx = Fixture::checking();
    let head = fx.commit(&SELECTED);
    let tools = fx.temp.join("tools");
    directory(&tools, 0o755);
    symlink(which("rm"), tools.join("rm")).expect("the link is made");
    fx.wrap_git_around(
        "if [ \"$3 $4\" = 'worktree add' ]; then rm -f \"$0\"; echo 'fatal: refused by the stand-in' >&2; exit 128; fi",
    );
    let mut searched = fx.bin.clone().into_os_string();
    searched.push(":");
    searched.push(&tools);
    let mut command = fx.tool();
    command.env("PATH", searched);
    let run = finished(spawn_with_input(
        &mut command,
        Fixture::input(&[(&head, &fx.base)]),
    ));
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    let lines: Vec<&str> = run.stderr.lines().collect();
    let [.., removal, add] = lines.as_slice() else {
        panic!("two lines end the run: {}", run.stderr);
    };
    assert!(
        removal.starts_with(&format!(
            "pre-push: could not remove worktree {}/kestrike-pre-push-",
            fx.top.join("target/pre-push.d").display()
        )) && removal.ends_with(": git: No such file or directory (os error 2)"),
        "{}",
        run.stderr
    );
    assert!(
        add.starts_with("pre-push: git -c core.sparseCheckout=false worktree add")
            && add.ends_with("fatal: refused by the stand-in"),
        "{}",
        run.stderr
    );
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    assert!(fx.left().is_empty(), "{:?}", fx.left());
    assert_eq!(fx.worktrees(), 1);
}

/// Git that can no longer start once the plan, the scan and the guard have read it fails the worktree add:
/// the tool prints `pre-push-checks: git: ` and the error after the removal's line, runs no check and
/// exits 1.
#[test]
fn a_git_that_cannot_start_for_the_add_exits_1() {
    let fx = Fixture::checking();
    let head = fx.commit(&[
        SELECTED[0],
        SELECTED[1],
        ("chaos/receipts/run/notes.txt", "n\n"),
    ]);
    let rm = which("rm");
    fx.wrap_git_around(&format!(
        "if [ \"$1\" = diff-tree ]; then \"{}\" -f \"$0\"; fi",
        rm.display()
    ));
    let mut command = fx.tool();
    command.env("PATH", &fx.bin);
    let run = finished(spawn_with_input(
        &mut command,
        Fixture::input(&[(&head, &fx.base)]),
    ));
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(
        run.stderr
            .ends_with(": git: No such file or directory (os error 2)\npre-push-checks: git: No such file or directory (os error 2)\n"),
        "{}",
        run.stderr
    );
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    assert!(fx.left().is_empty(), "{:?}", fx.left());
    assert_eq!(fx.worktrees(), 1);
}
