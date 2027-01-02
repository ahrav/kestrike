use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use super::chaos_checks::{
    CONTRACT_CHECK, CONTROLS, HOST_STOP_CASES, HOST_STOP_RUN, JUDGES_RUN, PROJECT, VALIDATOR_ROOT,
    contract_command,
};
use super::exits::WHERE;
use super::push::{
    Fixture, HOLDS_LOCK, ROW_LOCK, SELECTED, STUB, VALIDATOR, VERUS_PACKAGE, changed, directory,
    executable, index_and_worktree,
};

pub(super) const INPUT: &str = "scripts/host-stop-fixtures/operator.json";

pub(super) fn row(fx: &Fixture) -> (String, String) {
    let held = fx.commit(&[(HOST_STOP_CASES, "")]);
    let head = fx.commit(&[(INPUT, "{}\n")]);
    (held, head)
}

pub(super) fn own(fx: &Fixture) -> PathBuf {
    fx.top.join("target/pre-push.d")
}

pub(super) fn entries(directory: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(directory)
        .expect("the directory lists")
        .map(|entry| {
            entry
                .expect("the directory lists")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}

fn in_own(fx: &Fixture, worktree: &str) {
    let own = fs::canonicalize(own(fx)).expect("the tool's directory resolves");
    let worktree = Path::new(worktree);
    assert_eq!(worktree.parent(), Some(own.as_path()));
    let name = worktree
        .file_name()
        .expect("the worktree has a name")
        .to_string_lossy();
    assert!(name.starts_with("kestrike-pre-push-"), "{name}");
    assert!(!worktree.exists(), "{name} is removed");
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        .permissions()
        .mode()
        & 0o7777
}

fn put(path: &Path, text: &str) {
    fs::write(path, text).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    set_mode(path, 0o644);
}

fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

/// A parent directory's default ACL filters the child directory's requested mode in place of the
/// umask.
pub(crate) fn clear_default_list(path: &Path) {
    use std::os::unix::ffi::OsStrExt;

    let at = std::ffi::CString::new(path.as_os_str().as_bytes()).expect("the path holds no NUL");
    let name = c"system.posix_acl_default";
    // SAFETY: both names are NUL-terminated and outlive the call.
    let removed = unsafe { libc::lremovexattr(at.as_ptr(), name.as_ptr()) };
    let error = std::io::Error::last_os_error();
    let absent = [libc::ENODATA, libc::ENOTSUP, libc::EOPNOTSUPP].map(Some);
    assert!(
        removed == 0 || absent.contains(&error.raw_os_error()),
        "{}: {error}",
        path.display()
    );
}

fn refused(fx: &Fixture, head: &str, held: &str, reason: &str) {
    let stderr = refused_with(fx, head, held);
    assert!(
        stderr.ends_with(&format!("pre-push: failed: {HOST_STOP_RUN}: {reason}\n")),
        "{reason}: {stderr}"
    );
}

fn refused_with(fx: &Fixture, head: &str, held: &str) -> String {
    fx.clear();
    let run = fx.push(&[(head, held)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert_eq!(fx.ran(), Vec::<String>::new(), "{}", run.stderr);
    assert_eq!(fx.worktrees(), 1, "{}", run.stderr);
    run.stderr
}

fn runs(fx: &Fixture, head: &str, held: &str) -> String {
    fx.clear();
    let run = fx.push(&[(head, held)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), [HOST_STOP_RUN], "{}", run.stderr);
    assert_eq!(fx.worktrees(), 1);
    run.stderr
}

pub(super) fn real(path: &Path) -> PathBuf {
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => fs::canonicalize(parent)
            .unwrap_or_else(|error| panic!("{}: {error}", parent.display()))
            .join(name),
        _ => path.to_path_buf(),
    }
}

fn foreign(paths: &[&Path]) -> String {
    let named: Vec<String> = paths
        .iter()
        .map(|path| real(path).display().to_string())
        .collect();
    format!(
        "another user owns or can write {}, and so can configure Cargo or rustup in the tip's \
         worktree or replace its build; clear the group and other write bits of each named path \
         that you own, or push from a checkout below directories that only you can write",
        named.join(", ")
    )
}

fn linked(path: &Path) -> String {
    format!(
        "the Cargo or rustup entry {} is a link that another user owns, that names no file, or \
         whose target or route another user owns or can write; put a file of your own in its \
         place, or clear the group and other write bits of its target and of each directory on \
         the way to it",
        real(path).display()
    )
}

fn wider(path: &Path, top: &Path) -> String {
    format!(
        "its group or other users can write {}, and the checkout's top {} gives them no such \
         access; clear the write bits that the top lacks from each named path",
        real(path).display(),
        real(top).display()
    )
}

fn built(fx: &Fixture, build: &Path) {
    let build = build.display().to_string();
    assert_eq!(fx.targets(), [build.as_str()]);
    assert_eq!(fx.builds(), [format!("{build} 0 checkout")]);
}

fn overflow_group(top: &Path) -> Option<String> {
    let group = fs::metadata(top).expect("the top reads").gid();
    indistinct(
        fs::read("/proc/sys/kernel/overflowgid").map_err(|error| error.to_string()),
        group,
    )
}

/// `indistinct` is why the row passes no group write bit for the group id `group` beside the bytes
/// `read` of the overflow group file, or `None` where it passes one.
fn indistinct(read: Result<Vec<u8>, String>, group: u32) -> Option<String> {
    let file = "/proc/sys/kernel/overflowgid";
    let bytes = match read {
        Ok(bytes) => bytes,
        Err(error) => return Some(format!("{file} cannot be read: {error}")),
    };
    match super::push::overflow_id(&bytes) {
        None => Some(format!(
            "{file} holds no group id: {:?}",
            String::from_utf8_lossy(&bytes)
        )),
        Some(id) if id == group => Some(format!(
            "the checkout's group id {group} is the kernel's overflow group id"
        )),
        Some(_) => None,
    }
}

#[test]
fn the_overflow_group_file_is_read_as_the_tool_reads_it() {
    let read = |text: &str, group: u32| indistinct(Ok(text.as_bytes().to_vec()), group);
    assert_eq!(read("65534\n", 1000), None);
    assert_eq!(read("0\n", 1000), None);
    let own = "the checkout's group id 1000 is the kernel's overflow group id";
    assert_eq!(read("1000\n", 1000).as_deref(), Some(own));
    for text in [
        "",
        "\n",
        "65534",
        "065534\n",
        " 65534\n",
        "65534\n\n",
        "4294967295\n",
        "4294967296\n",
        "000000000000001000\n",
        "x\n",
    ] {
        let unread = read(text, 1000).unwrap_or_else(|| panic!("{text:?} holds no id"));
        assert!(
            unread.starts_with("/proc/sys/kernel/overflowgid holds no group id: "),
            "{text:?}: {unread}"
        );
    }
    assert_eq!(
        indistinct(Err("denied".to_owned()), 1000).as_deref(),
        Some("/proc/sys/kernel/overflowgid cannot be read: denied")
    );
    assert_eq!(
        indistinct(Ok(b"65534\xff\n".to_vec()), 1000).map(|_| ()),
        Some(())
    );
}

fn unreported(path: &Path) -> Option<String> {
    use std::os::unix::ffi::OsStrExt;

    if let Some(reason) = overflow_group(path) {
        return Some(reason);
    }

    let at = std::ffi::CString::new(path.as_os_str().as_bytes()).expect("the path holds no NUL");
    let probe = |name: &std::ffi::CStr| {
        // SAFETY: both names are NUL-terminated and outlive the call, and a null buffer of size 0
        // asks for the value's size alone.
        let size = unsafe { libc::lgetxattr(at.as_ptr(), name.as_ptr(), std::ptr::null_mut(), 0) };
        (size, std::io::Error::last_os_error())
    };
    let (posix, error) = probe(c"system.posix_acl_access");
    if posix >= 0 {
        return Some(format!("{} carries an access list", path.display()));
    }
    if error.raw_os_error() != Some(libc::ENODATA) {
        return Some(format!(
            "the file system of {} cannot report that an entry carries no access list: {error}",
            path.display()
        ));
    }
    let (nfs4, error) = probe(c"system.nfs4_acl");
    let absent = [libc::ENOTSUP, libc::EOPNOTSUPP, libc::ENODATA].map(Some);
    if nfs4 < 0 && absent.contains(&error.raw_os_error()) {
        return None;
    }
    Some(format!(
        "the file system of {} may keep an NFSv4 access list: {}",
        path.display(),
        if nfs4 >= 0 {
            "the attribute system.nfs4_acl is found".to_owned()
        } else {
            error.to_string()
        }
    ))
}

fn above(directory: &Path, entry: &Path) -> bool {
    let planted = fs::read(entry).expect("the planted entry reads");
    directory.ancestors().any(|ancestor| {
        fs::read(ancestor.join(".cargo/config.toml")).is_ok_and(|bytes| bytes == planted)
    })
}

/// `host_tmp_refusal` is the whole line with which the tool has to refuse the host's `/tmp` as its
/// scratch directory where the owner of the resolved directory is neither id 0 nor the test's
/// user: the tool refuses such a directory by its owner under every map of user ids, and the line
/// names the id. It is `None` for every other `/tmp`. That holds one that is no directory. It also
/// holds one of id 0 or of the test's user that its group or other users can write with no sticky
/// bit: the tool refuses it by its mode, or by its owner under a map in which it does not take
/// that id for root's or the user's, so the directory's status does not say which line is owed.
fn host_tmp_refusal() -> Option<String> {
    let status = fs::metadata("/tmp").ok().filter(fs::Metadata::is_dir)?;
    // SAFETY: `getuid` takes no argument and touches no memory.
    let me = unsafe { libc::getuid() };
    (![0, me].contains(&status.uid())).then(|| {
        format!(
            "pre-push: the scratch directory /tmp reads as owned by the user id {}, which is \
             neither your id nor one the tool takes for root's; set TMPDIR to a private \
             directory, one that you own and only you can write\n",
            status.uid()
        )
    })
}

/// The tool judges its scratch directory at its start, ahead of the read of which rows a push
/// selects. Where [`host_tmp_refusal`] reads that the tool has to refuse the host's `/tmp`, each
/// round holds the tool to that refusal: exit 2, nothing on standard output, that one line on
/// standard error, no line in the execution logs, and the checkout and the list of worktrees as
/// they stood ahead of the push. The row cannot run on such a host, so the arm fails where
/// `KESTRIKE_REQUIRE_BODY` is set. On every other `/tmp` the tool has to run the row under the
/// checkout.
#[test]
fn a_push_that_selects_the_row_with_tmpdir_unset_runs_it_under_the_checkout() {
    let mut fx = Fixture::new();
    let (held, head) = row(&fx);
    let owed = host_tmp_refusal();
    for value in [None, Some("")] {
        fx.clear();
        match value {
            Some(value) => fx.set("TMPDIR", value),
            None => fx.unset("TMPDIR"),
        }
        let stood = || index_and_worktree(&fx.top, &|| fx.command("git"));
        let before = owed.as_ref().map(|_| stood());
        let run = fx.push(&[(&head, &held)]);
        if let (Some(line), Some(before)) = (&owed, &before) {
            assert_eq!(
                (run.code, run.stdout.as_str(), run.stderr.as_str()),
                (Some(2), "", line.as_str()),
                "{value:?}"
            );
            let logs = [fx.ran(), fx.cargo_dirs(), fx.cargo_args()].concat();
            assert_eq!(logs, Vec::<String>::new(), "{value:?}");
            assert_eq!(changed(before, &stood()), Vec::<String>::new(), "{value:?}");
            assert_eq!(fx.worktrees(), 1, "{value:?}");
            assert!(
                std::env::var_os("KESTRIKE_REQUIRE_BODY").is_none(),
                "{value:?}: a case whose body cannot run on the host gives no verdict under \
                 KESTRIKE_REQUIRE_BODY: the tool has to refuse this host's /tmp: {line}"
            );
            continue;
        }
        assert_eq!(run.code, Some(0), "{value:?}: {}", run.stderr);
        assert_eq!(fx.ran(), [HOST_STOP_RUN], "{value:?}");
        let dirs = fx.cargo_dirs();
        assert_eq!(dirs.len(), 1, "{dirs:?}");
        in_own(&fx, &dirs[0]);
        assert_eq!(mode(&own(&fx)), 0o700);
        assert_eq!(entries(&own(&fx)), Vec::<String>::new());
        assert_eq!(entries(&fx.top.join("target/tools")), ["pre-push.lock"]);
        assert_eq!(mode(&fx.top.join(ROW_LOCK)), 0o600);
        assert_eq!(fx.worktrees(), 1);
    }
}

#[test]
fn a_cargo_configuration_planted_in_the_scratch_parent_is_not_above_the_row_s_worktree() {
    let fx = Fixture::checking();
    let planted = fx.tmp.join(".cargo/config.toml");
    directory(&fx.tmp.join(".cargo"), 0o755);
    put(&planted, "[alias]\nplanted = \"version\"\n");
    let (held, head) = row(&fx);
    let run = fx.push(&[(&head, &held)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    let dirs = fx.cargo_dirs();
    assert_eq!(dirs.len(), 1, "{dirs:?}");
    assert!(!above(Path::new(&dirs[0]), &planted), "{dirs:?}");
    fx.wrap_git_around(WHERE);
    let plain = fx.commit(&[(VERUS_PACKAGE, "// plain\n")]);
    let run = fx.push(&[(&plain, &head)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(run.reconciled(&plain), "{}", run.stderr);
    let logged = fs::read_to_string(fx.logged(".where")).expect("the check logs its directory");
    let directory = logged.lines().next().expect("the directory is logged");
    assert!(above(Path::new(directory), &planted), "{directory}");
}

#[test]
fn a_tip_with_no_cargo_row_keeps_its_worktree_under_the_scratch_parent() {
    let fx = Fixture::checking();
    fx.wrap_git_around(WHERE);
    let plain = fx.commit(&[(VERUS_PACKAGE, "// plain\n")]);
    let run = fx.push(&[(&plain, &fx.base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(run.reconciled(&plain), "{}", run.stderr);
    assert_eq!(entries(&fx.top), ["Cargo.lock"]);
    let (held, head) = row(&fx);
    fx.clear();
    let run = fx.push(&[(&plain, &fx.base), (&head, &held)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    let tmp = fs::canonicalize(&fx.tmp).expect("the tool's TMPDIR resolves");
    let logged = fs::read_to_string(fx.logged(".where")).expect("the check logs its directory");
    let mut lines = logged.lines();
    let directory = Path::new(lines.next().expect("the directory is logged"));
    assert_eq!(directory.parent(), Some(tmp.as_path()), "{logged}");
    assert_eq!(lines.next(), Some("drwx------"), "{logged}");
    let dirs = fx.cargo_dirs();
    assert_eq!(dirs.len(), 1, "{dirs:?}");
    in_own(&fx, &dirs[0]);
    assert!(fx.left().is_empty(), "{:?}", fx.left());
    assert_eq!(fx.worktrees(), 1);
}

/// This case requires Linux because the judges' Cargo row runs only on Linux.
#[cfg(target_os = "linux")]
#[test]
fn the_mixed_tip_shares_its_lock_with_cargo_and_uses_private_base_worktrees() {
    let fx = Fixture::checking();
    let held = fx.commit(&[(HOST_STOP_CASES, "")]);
    let head = fx.commit(&[
        (INPUT, "{}\n"),
        ("chaos/notes.md", "n\n"),
        (CONTROLS, "edited\n"),
        (VALIDATOR, &format!("# env\n{STUB}")),
    ]);
    fx.wrap_git_around(&format!(
        "{HOLDS_LOCK}if [ \"$1\" = worktree ]; then printf '%s %s\\n' \"$2\" \"$(holds_lock)\" >> \"$STUB_LOG.git\"; fi\n\
         if [ \"$3\" = worktree ]; then printf '%s %s\\n' \"$4\" \"$(holds_lock)\" >> \"$STUB_LOG.git\"; fi"
    ));
    let run = fx.push(&[(&head, &held)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(
        fx.ran(),
        [
            CONTRACT_CHECK,
            CONTRACT_CHECK,
            JUDGES_RUN,
            JUDGES_RUN,
            HOST_STOP_RUN
        ]
    );
    assert_eq!(
        fx.lines(".lock"),
        ["yes", "no", "yes"],
        "only shared-target cargo processes inherit the descriptor"
    );
    assert_eq!(
        fx.lines(".fds"),
        ["no"],
        "the contract uses a private target"
    );
    assert_eq!(
        fx.lines(".git"),
        [
            "add no",
            "add no",
            "remove no",
            "add no",
            "remove no",
            "remove no"
        ],
        "Git's children hold no descriptor of the lock"
    );
    let logged = fs::read_to_string(fx.logged(".where")).expect("the check logs its directory");
    let mut lines = logged.lines();
    let directory = lines.next().expect("the directory is logged");
    let dirs = fx.cargo_dirs();
    assert_eq!(dirs.len(), 3);
    assert_eq!([dirs[0].as_str(), dirs[2].as_str()], [directory; 2]);
    assert_ne!(dirs[1], directory);
    in_own(&fx, directory);
    assert_eq!(lines.next(), Some("drwx------"), "{logged}");
    assert!(fx.left().is_empty(), "{:?}", fx.left());
}

/// `ahead_of_checks` has the stand-in `check-runner` of `fx` run the shell text `acts`, in the
/// worktree of its check, ahead of its own.
fn ahead_of_checks(fx: &Fixture, acts: &str) {
    let runner = fx.bin.join("check-runner");
    let own = fs::read_to_string(&runner).expect("the stand-in reads");
    let first = format!("#!/bin/sh\n{acts}");
    executable(&runner, &own.replacen("#!/bin/sh\n", &first, 1));
}

/// The worktree of a tip and the one of its base stay whole where a link stands at their names by
/// their removal, through which Git would empty the directory that it leads to. The check itself
/// moves the worktree it runs in and leaves such a link. The contract check runs in both, the
/// push passes as its checks do, one line names each worktree, and both moved directories keep
/// their files. The case refuses either caller that runs the two removals without the question
/// that comes ahead of them.
#[test]
fn a_worktree_moved_behind_a_link_stays_whole_and_the_checks_decide_the_exit() {
    let fx = Fixture::checking();
    let head = fx.commit(&[("chaos/notes.md", "n\n")]);
    ahead_of_checks(
        &fx,
        "mv \"$PWD\" \"$PWD-aside\" && ln -s \"$PWD-aside\" \"$PWD\" || exit 9\n",
    );
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), [CONTRACT_CHECK; 2]);
    let mut moved = entries(&own(&fx));
    moved.retain(|name| name.ends_with("-aside"));
    let whole = |name: &String| own(&fx).join(name).join(VALIDATOR).is_file();
    assert_eq!(moved.iter().filter(|name| whole(name)).count(), 2);
    let stay = run.stderr.matches(" stays, since another entry stands at ");
    assert_eq!((stay.count(), fx.worktrees()), (2, 3), "{}", run.stderr);
}

/// Git's removal of a worktree empties the directory that Git keeps for it in the repository's own
/// as well, so both callers read that directory behind their add and ask of it too. The check that
/// runs in both worktrees puts another directory in its place. Both worktrees stay whole and
/// registered, one line for each names that directory, and the push passes as its checks do. The case
/// refuses either caller that does not read the directory ahead of its first check.
#[test]
fn a_worktree_whose_directory_of_git_was_replaced_stays_and_the_checks_decide_the_exit() {
    let fx = Fixture::checking();
    let head = fx.commit(&[("chaos/notes.md", "n\n")]);
    let replacing = "kept=$(sed -n 's/^gitdir: //p' .git)\n\
         aside=\"$STUB_LOG.kept-${kept##*/}\"\n\
         mv \"$kept\" \"$aside\" && cp -R \"$aside\" \"$kept\" || exit 9\n";
    ahead_of_checks(&fx, replacing);
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), [CONTRACT_CHECK; 2]);
    let stay = run.stderr.lines().filter(|line| {
        let since = line.split_once(" stays, since another entry stands at ");
        since.is_some_and(|(_, entry)| entry.contains("/worktrees/kestrike-pre-push-"))
    });
    assert_eq!((stay.count(), fx.worktrees()), (2, 3), "{}", run.stderr);
}

/// The tool writes files of its own into a worktree ahead of each check, so each check starts only
/// in the worktree that the tool made. The stand-in Git leaves another state behind its add: a link
/// at the worktree's name to the moved directory, or a worktree with no `.git` file, for which the
/// tool cannot tell which directory Git keeps. No check runs, the push fails, the worktree stays
/// registered with one line, and the directory that the link leads to holds no build directory.
#[test]
fn no_check_starts_in_a_worktree_that_is_not_the_one_the_tool_added() {
    let moved = "mv \"$7\" \"$7-aside\" && ln -s \"$7-aside\" \"$7\"";
    let nameless = "mv \"$7/.git\" \"$7/.git-aside\"";
    for (leaves, stays) in [
        (moved, " stays, since another entry stands at "),
        (nameless, "/.git cannot be read: No such file or directory"),
    ] {
        let fx = Fixture::checking();
        let head = fx.commit(&[("chaos/notes.md", "n\n")]);
        fx.wrap_git_around(&format!(
            "if [ \"$3 $4\" = 'worktree add' ]; then\n\
             \"${{0%/*}}/../delegate/git\" \"$@\" && {leaves}\nexit\nfi"
        ));
        let run = fx.push(&[(&head, &fx.base)]);
        assert_eq!(run.code, Some(1), "{}", run.stderr);
        assert!(fx.ran().is_empty(), "{leaves}: {:?}", fx.ran());
        let lines = run.stderr.lines();
        let stay = lines.filter(|line| line.contains(": the worktree ") && line.contains(stays));
        assert_eq!((stay.count(), fx.worktrees()), (1, 2), "{}", run.stderr);
        for name in entries(&own(&fx)) {
            let built = own(&fx).join(&name).join("target");
            assert!(!built.exists(), "{leaves}: the tool wrote {built:?}");
        }
    }
}

/// A check is started only in a worktree that holds the pushed tip, since its result is reported
/// against that tip. The contract check, which runs ahead of the judges' cases, leaves the tip's
/// worktree with a changed tracked file or at another commit: the cases do not start, and the
/// push fails by that file and by that `HEAD`. A file that the tip does not name refuses nothing,
/// as a build that a check leaves is one, and neither does the push of an annotated tag, whose
/// worktree stands at the commit that the tag leads to.
#[cfg(target_os = "linux")]
#[test]
fn no_check_starts_in_a_worktree_that_an_earlier_check_left_at_other_files_or_another_commit() {
    let changed = "its worktree holds \"chaos/notes.md\" otherwise than ";
    let commits = "git -c user.name=a -c user.email=a@example.com commit -q --allow-empty -m a";
    for (leaves, said) in [
        ("echo changed > chaos/notes.md", Some(changed)),
        ("rm chaos/notes.md", Some(changed)),
        (commits, Some("the HEAD of its worktree names ")),
        (": > chaos/left.md", None),
    ] {
        let fx = Fixture::checking();
        let head = fx.commit(&SELECTED);
        fx.git(&["tag", "-a", "-m", "a tag", "annotated", &head]);
        let tag = fx.git(&["rev-parse", "annotated"]);
        let acts = format!("[ ! -f chaos/notes.md ] || {{ {leaves}; }} || exit 9\n");
        ahead_of_checks(&fx, &acts);
        for tip in [&head, &tag] {
            fx.clear();
            let run = fx.push(&[(tip, &fx.base)]);
            assert_eq!(run.code, Some(i32::from(said.is_some())), "{}", run.stderr);
            let judged = fx.ran().iter().filter(|ran| **ran == JUDGES_RUN).count();
            let started = if said.is_some() { 0 } else { 2 };
            assert_eq!(judged, started, "{leaves}: {}", run.stderr);
            let failed: Vec<String> = said
                .iter()
                .map(|said| format!("{JUDGES_RUN}: {said}"))
                .collect();
            let failures = run.failures();
            assert_eq!(failures.len(), failed.len(), "{}", run.stderr);
            for (failure, failed) in failures.iter().zip(&failed) {
                assert!(failure.starts_with(failed), "{failure}");
            }
            assert_eq!(fx.worktrees(), 1);
        }
    }
}

/// The comparison with the commit starts Git in the worktree and passes through a link at its name,
/// so the worktree is asked for once more behind it. The stand-in Git moves the worktree behind the
/// comparison's first question and leaves a link to it there: no check starts, the push fails by
/// that link, and the moved directory holds no build directory.
#[cfg(target_os = "linux")]
#[test]
fn no_check_starts_in_a_worktree_that_was_moved_during_its_comparison() {
    let fx = Fixture::checking();
    let head = fx.commit(&[("chaos/notes.md", "n\n")]);
    fx.wrap_git_around(
        "case \"$1:$2:$3:$4\" in -C:*/kestrike-pre-push-*:rev-parse:HEAD)\n\
         \"${0%/*}/../delegate/git\" \"$@\" || exit\n\
         [ -h \"$2\" ] || { mv \"$2\" \"$2-aside\" && ln -s \"$2-aside\" \"$2\"; }\nexit;;\nesac",
    );
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    let failures = run.failures();
    assert_eq!(failures.len(), 1, "{}", run.stderr);
    assert!(
        failures[0].contains("another entry stands at "),
        "{}",
        failures[0]
    );
    let moved = entries(&own(&fx));
    let moved = moved.iter().filter(|name| name.ends_with("-aside"));
    let moved: Vec<_> = moved.map(|name| own(&fx).join(name)).collect();
    assert_eq!(moved.len(), 1, "the comparison ran");
    assert!(!moved[0].join("target").exists(), "nothing is built there");
}

/// A worktree holds each file of its commit also where the checkout that is pushed from is sparse.
/// Git gives a new worktree the sparse patterns of the one that it is added from, and the tool's add
/// turns them off. The checkout leaves out `crates/`, the contract check finds a file of that
/// directory in the tip's worktree and in the base's, and the push passes. The case refuses an add
/// without the option: its worktree lacks the file, so the comparison with the commit stops each
/// check on Linux, and the check's own look fails it elsewhere.
#[test]
fn a_push_from_a_sparse_checkout_runs_its_checks_over_the_whole_commit() {
    let fx = Fixture::checking();
    let head = fx.commit(&[("chaos/notes.md", "n\n")]);
    fx.git(&["sparse-checkout", "set", "--no-cone", "/*", "!/crates/"]);
    let left_out = fx.repo.join("crates/plain.rs");
    assert!(!left_out.exists(), "the checkout is sparse");
    ahead_of_checks(&fx, "[ -f crates/plain.rs ] || exit 9\n");
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), [CONTRACT_CHECK; 2]);
}

/// What a base's tree lacks is read of its commit, and its worktree is held to the base ahead of the
/// base's check. The stand-in Git leaves another state behind the add of the base's worktree: one
/// without the ledger, or a link at its name to a directory that holds none. The push fails by the
/// file and by the link, and the base's check does not start. What the tip adds is read of its
/// commit too: a check that takes the ledger out of the tip's worktree leaves a base without one
/// skipped as before.
#[test]
fn a_base_s_worktree_that_does_not_hold_the_base_decides_no_comparison() {
    let ledger = [
        ("chaos/ledger.json", "{}\n"),
        ("chaos/project.yaml", PROJECT),
    ];
    for (leaves, said) in [
        (
            "rm \"$7/chaos/ledger.json\"",
            "its worktree holds \"chaos/ledger.json\" otherwise than ",
        ),
        (
            "mv \"$7\" \"$7-aside\" && mkdir \"$7-other\" && cp \"$7-aside/.git\" \"$7-other\" \
             && ln -s \"$7-other\" \"$7\"",
            "another entry stands at ",
        ),
    ] {
        let fx = Fixture::checking();
        let base = fx.commit(&[&ledger[..], &[(VALIDATOR_ROOT, "v\n")]].concat());
        let head = fx.commit(&[("chaos/notes.md", "n\n")]);
        fx.wrap_git_around(&format!(
            "if [ \"$3 $4 $8\" = 'worktree add {base}' ]; then\n\
             \"${{0%/*}}/../delegate/git\" \"$@\" && {leaves}\nexit\nfi"
        ));
        let run = fx.push(&[(&head, &base)]);
        assert_eq!(run.code, Some(1), "{leaves}: {}", run.stderr);
        assert_eq!(fx.ran(), [CONTRACT_CHECK], "the tip's check alone starts");
        let failures = run.failures();
        assert_eq!(failures.len(), 1, "{}", run.stderr);
        assert!(failures[0].contains(said), "{}", failures[0]);
    }
    let fx = Fixture::checking();
    let head = fx.commit(&ledger);
    ahead_of_checks(&fx, "rm chaos/ledger.json || exit 9\n");
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(fx.ran(), [CONTRACT_CHECK], "the tip's check alone starts");
    let adds = ": the tip adds chaos/ledger.json to this commit's tree, so ";
    assert!(run.stderr.contains(adds), "{}", run.stderr);
    let compared = |failure: &&str| failure.starts_with(&contract_command());
    assert!(!run.failures().iter().any(compared), "{}", run.stderr);
}

/// A file that the checkout leaves in the base's worktree under the ledger's name, and that the base
/// does not hold, is not the base's: the comparison with the commit passes such a file over. The
/// stand-in Git leaves one behind the add, and the base is skipped as one that the tip adds the
/// ledger to, with no contract check started in its worktree.
#[test]
fn a_marker_that_stands_in_the_base_s_worktree_alone_is_not_the_base_s() {
    let fx = Fixture::checking();
    let base = &fx.base;
    let head = fx.commit(&[
        ("chaos/ledger.json", "{}\n"),
        ("chaos/project.yaml", PROJECT),
    ]);
    fx.wrap_git_around(&format!(
        "if [ \"$3 $4 $8\" = 'worktree add {base}' ]; then\n\
         \"${{0%/*}}/../delegate/git\" \"$@\" && mkdir -p \"$7/chaos\" && echo '{{}}' > \"$7/chaos/ledger.json\"\n\
         exit\nfi"
    ));
    let run = fx.push(&[(&head, base)]);
    let ran = fx.ran();
    let contract = ran.iter().filter(|ran| **ran == CONTRACT_CHECK).count();
    assert_eq!(
        contract, 1,
        "the tip's contract check alone starts: {ran:?}"
    );
    let adds = ": the tip adds chaos/ledger.json to this commit's tree, so ";
    assert!(run.stderr.contains(adds), "{}", run.stderr);
}

/// The base's worktree is asked for behind its add, directly ahead of its build, and the markers are
/// listed ahead of that add, while the directory that the tool made for the worktree stands empty.
/// The stand-in Git puts another empty directory at that name while it lists the base's entry of the
/// validator, and the add goes into that one: the push fails by that directory, the base's check
/// does not start, and nothing is built there.
#[test]
fn a_base_s_worktree_that_is_replaced_while_its_marker_is_read_gets_no_build() {
    let fx = Fixture::checking();
    let base = fx.commit(&[
        ("chaos/ledger.json", "{}\n"),
        ("chaos/project.yaml", PROJECT),
        (VALIDATOR_ROOT, "v\n"),
    ]);
    let head = fx.commit(&[("chaos/notes.md", "n\n")]);
    let named = fx.temp.join("base-worktree");
    let (at, made) = (named.display(), own(&fx).display().to_string());
    fx.wrap_git_around(&format!(
        "if [ \"$1 $4\" = 'ls-tree {base}' ]; then\n\
         for tree in '{made}'/kestrike-pre-push-*; do\n\
         case \"$tree\" in *-aside) continue;; esac\n\
         [ ! -d \"$tree\" ] || [ -e \"$tree/.git\" ] || {{ mv \"$tree\" \"$tree-aside\" && mkdir \"$tree\" \
         && printf '%s' \"$tree\" > '{at}' || exit 9; }}\n\
         done\nfi"
    ));
    let run = fx.push(&[(&head, &base)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert_eq!(fx.ran(), [CONTRACT_CHECK], "the tip's check alone starts");
    let failures = run.failures();
    assert_eq!(failures.len(), 1, "{}", run.stderr);
    assert!(
        failures[0].contains("another entry stands at "),
        "{}",
        failures[0]
    );
    let replaced = fs::read_to_string(&named).expect("the worktree's path is read");
    let replaced = Path::new(&replaced);
    assert!(replaced.join(".git").is_file(), "the add went elsewhere");
    assert!(!replaced.join("target").exists(), "nothing is built there");
}

/// The name of a worktree that Git has removed is free for the next one, so the tool removes nothing
/// by it. The stand-in Git runs the removal and puts another directory with a file at the name, and
/// that directory stays, whether Git then reports the removal as made or as failed.
#[test]
fn a_directory_that_takes_the_name_of_a_removed_worktree_stays() {
    for status in [0, 1] {
        let fx = Fixture::checking();
        let head = fx.commit(&[("chaos/notes.md", "n\n")]);
        fx.wrap_git_around(&format!(
            "if [ \"$1 $2\" = 'worktree remove' ]; then\n\
             \"${{0%/*}}/../delegate/git\" \"$@\" && mkdir \"$5\" && : > \"$5/theirs\" || exit 9\n\
             exit {status}\nfi"
        ));
        let run = fx.push(&[(&head, &fx.base)]);
        assert_eq!(run.code, Some(0), "{}", run.stderr);
        let left = entries(&own(&fx));
        let whole = |name: &&String| own(&fx).join(name).join("theirs").is_file();
        let whole = left.iter().filter(whole).count();
        assert_eq!((left.len(), whole), (2, 2), "{left:?}");
        let failed = run.stderr.matches("pre-push: could not remove worktree ");
        assert_eq!(failed.count(), 2 * status, "{}", run.stderr);
    }
}

#[test]
fn an_entry_in_the_place_of_the_tool_s_directory_is_refused_with_its_line() {
    let fx = Fixture::new();
    let (held, head) = row(&fx);
    let tools = fx.top.join("target");
    directory(&tools, 0o755);
    let own = own(&fx);
    let elsewhere = fx.temp.join("elsewhere");
    directory(&elsewhere, 0o700);
    type Step = fn(&Path, &Path);
    let states: [(&str, Step, Step); 4] = [
        (
            "is a link",
            |own, elsewhere| symlink(elsewhere, own).expect("the link is made"),
            |own, _| fs::remove_file(own).expect("the link is removed"),
        ),
        (
            "is a link",
            |own, _| symlink("absent", own).expect("the link is made"),
            |own, _| fs::remove_file(own).expect("the link is removed"),
        ),
        (
            "is no directory",
            |own, _| fs::write(own, "").expect("the file is made"),
            |own, _| fs::remove_file(own).expect("the file is removed"),
        ),
        (
            "is writable by its group or by other users",
            |own, _| directory(own, 0o770),
            |own, _| fs::remove_dir(own).expect("the directory is removed"),
        ),
    ];
    for (state, make, clear) in states {
        make(&own, &elsewhere);
        let run = fx.push(&[(&head, &held)]);
        assert_eq!(run.code, Some(2), "{state}: {}", run.stderr);
        assert!(
            run.stderr.ends_with(&format!(
                "pre-push: the worktree directory {} {state}; remove it with no push of this \
                 checkout running, and the next push makes it\n",
                own.display()
            )),
            "{state}: {}",
            run.stderr
        );
        assert_eq!(fx.ran(), Vec::<String>::new(), "{state}");
        assert_eq!(fx.worktrees(), 1, "{state}");
        assert!(entries(&elsewhere).is_empty(), "{state}");
        assert!(!tools.join("absent").exists(), "{state}");
        clear(&own, &elsewhere);
    }
    let run = fx.push(&[(&head, &held)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), [HOST_STOP_RUN]);
    fx.clear();
    let run = fx.push(&[(&head, &held)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), [HOST_STOP_RUN]);
    assert_eq!(entries(&own), Vec::<String>::new());
}

#[test]
fn a_configuration_file_that_differs_from_the_tip_s_is_named_and_the_row_still_runs() {
    let fx = Fixture::new();
    let held = fx.commit(&[
        (HOST_STOP_CASES, ""),
        (".cargo/config.toml", "[alias]\ntip = \"version\"\n"),
    ]);
    let head = fx.commit(&[(INPUT, "{}\n")]);
    let note = |name: &str| {
        format!(
            "pre-push: {}: the working copy's {name} differs from the tip's; the row's build reads \
             the working copy's configuration beside the tip's\n",
            &head[..12]
        )
    };
    let noted = |fx: &Fixture| -> Vec<String> {
        fx.clear();
        let run = fx.push(&[(&head, &held)]);
        assert_eq!(run.code, Some(0), "{}", run.stderr);
        assert_eq!(fx.ran(), [HOST_STOP_RUN]);
        run.stderr
            .lines()
            .filter(|line| line.contains("the working copy's"))
            .map(|line| format!("{line}\n"))
            .collect()
    };
    let config = fx.top.join(".cargo/config.toml");
    assert_eq!(noted(&fx), [note(".cargo/config.toml")]);
    directory(&fx.top.join(".cargo"), 0o755);
    put(&config, "[alias]\ntip = \"version\"\n");
    assert_eq!(noted(&fx), Vec::<String>::new());
    put(&config, "[alias]\ntip = \"version\"\nown = \"version\"\n");
    assert_eq!(noted(&fx), [note(".cargo/config.toml")]);
    put(&fx.top.join("rust-toolchain.toml"), "[toolchain]\n");
    assert_eq!(
        noted(&fx),
        [note(".cargo/config.toml"), note("rust-toolchain.toml")]
    );
    put(&config, "[alias]\ntip = \"version\"\n");
    assert_eq!(noted(&fx), [note("rust-toolchain.toml")]);
    fs::remove_file(fx.top.join("rust-toolchain.toml")).expect("the file is removed");
    directory(&fx.top.join("rust-toolchain"), 0o755);
    assert_eq!(noted(&fx), [note("rust-toolchain")]);
    fs::remove_dir(fx.top.join("rust-toolchain")).expect("the directory is removed");
    let long = "#".repeat((1 << 20) + 1);
    put(&fx.top.join(".cargo/config"), &long);
    let both = fx.commit(&[(".cargo/config", &long), (INPUT, "{\"x\": 1}\n")]);
    fx.clear();
    let run = fx.push(&[(&both, &head)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(
        run.stderr.contains(&format!(
            "pre-push: {}: the working copy's .cargo/config differs from the tip's",
            &both[..12]
        )),
        "{}",
        run.stderr
    );
    assert_eq!(fx.ran(), [HOST_STOP_RUN]);
}

#[test]
fn a_worktree_under_the_working_copy_itself_is_added_and_removed_as_under_the_scratch_parent() {
    let mut fx = Fixture::new();
    fx.top = fx.repo.clone();
    let (held, head) = row(&fx);
    let run = fx.push(&[(&head, &held)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), [HOST_STOP_RUN]);
    let dirs = fx.cargo_dirs();
    assert_eq!(dirs.len(), 1, "{dirs:?}");
    in_own(&fx, &dirs[0]);
    assert_eq!(fx.worktrees(), 1);
    assert_eq!(fx.git(&["status", "--porcelain"]), "?? target/");
    assert_eq!(fx.git(&["rev-parse", "HEAD"]), head);
}

#[test]
fn a_tip_without_a_manifest_at_its_top_fails_the_row_before_cargo_starts() {
    let fx = Fixture::new();
    let (held, head) = row(&fx);
    fx.git(&["rm", "-q", "--", "Cargo.toml"]);
    let bare = fx.commit(&[(INPUT, "{\"x\": 1}\n")]);
    fs::write(fx.top.join("Cargo.toml"), "[workspace]\n").expect("the checkout's manifest is made");
    let run = fx.push(&[(&bare, &head)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(
        run.stderr.ends_with(&format!(
            "pre-push: failed: {HOST_STOP_RUN}: the tip holds no Cargo.toml at its top, and Cargo \
             would build the workspace of the checkout above the worktree\n"
        )),
        "{}",
        run.stderr
    );
    assert_eq!(fx.ran(), Vec::<String>::new());
    assert_eq!(fx.worktrees(), 1);
    let run = fx.push(&[(&head, &held)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), [HOST_STOP_RUN]);
}

/// From the worktree under `target/pre-push.d`, the link's target is the manifest of the checkout's top.
#[test]
fn a_tip_whose_manifest_is_a_link_fails_the_row_before_cargo_starts() {
    let fx = Fixture::new();
    let (held, head) = row(&fx);
    fs::write(fx.top.join("Cargo.toml"), "[workspace]\n").expect("the checkout's manifest is made");
    let linked = fx.link("Cargo.toml", "../../../Cargo.toml");
    let run = fx.push(&[(&linked, &held)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(
        run.stderr.ends_with(&format!(
            "pre-push: failed: {HOST_STOP_RUN}: the tip's Cargo.toml is a link, and Cargo would \
             read the file the link names in place of a manifest the tip holds\n"
        )),
        "{}",
        run.stderr
    );
    assert_eq!(fx.ran(), Vec::<String>::new());
    assert_eq!(fx.worktrees(), 1);
    let run = fx.push(&[(&head, &held)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), [HOST_STOP_RUN]);
}

fn volumes(fx: &Fixture) -> (PathBuf, PathBuf) {
    let shared = fx.temp.join("shared");
    let private = fx.temp.join("private");
    for (at, mode) in [(&shared, 0o1777), (&private, 0o700)] {
        directory(&at.join("volume/target"), 0o755);
        set_mode(at, mode);
    }
    (shared, private)
}

#[test]
fn a_build_directory_linked_below_a_shared_directory_fails_the_row_by_its_physical_lineage() {
    let fx = Fixture::new();
    let (held, head) = row(&fx);
    let (shared, private) = volumes(&fx);
    let target = fx.top.join("target");
    symlink(private.join("volume/target"), &target).expect("the link is made");
    runs(&fx, &head, &held);
    let dirs = fx.cargo_dirs();
    let physical = fs::canonicalize(&private).expect("the private directory resolves");
    built(&fx, &physical.join("volume/target/tools"));
    assert!(
        Path::new(&dirs[0]).starts_with(physical.join("volume/target/pre-push.d")),
        "{dirs:?}"
    );
    fs::remove_file(&target).expect("the link is removed");
    symlink(shared.join("volume/target"), &target).expect("the link is made");
    let physical = fs::canonicalize(&shared).expect("the shared directory resolves");
    refused(&fx, &head, &held, &foreign(&[&physical]));
}

#[test]
fn a_configuration_file_above_a_linked_target_is_named_and_the_top_s_is_not() {
    let fx = Fixture::new();
    let (held, head) = row(&fx);
    let (_, private) = volumes(&fx);
    put(&fx.top.join("rust-toolchain.toml"), "[toolchain]\n");
    let differs = format!(
        "pre-push: {}: the working copy's rust-toolchain.toml differs from the tip's; the row's \
         build reads the working copy's configuration beside the tip's\n",
        &head[..12]
    );
    let temp = fs::canonicalize(&fx.temp).expect("the fixture's directory resolves");
    let stands = |stderr: &str| -> Vec<String> {
        let prefix = format!("pre-push: {}: {}/", &head[..12], temp.display());
        stderr
            .lines()
            .filter_map(|line| line.strip_prefix(&prefix))
            .filter_map(|rest| {
                rest.strip_suffix(
                    " stands above the tip's worktree, where the row's Cargo and rustup look \
                     for configuration",
                )
            })
            .map(str::to_owned)
            .collect()
    };
    let stderr = runs(&fx, &head, &held);
    assert!(stderr.contains(&differs), "{stderr}");
    assert_eq!(stands(&stderr), Vec::<String>::new(), "{stderr}");
    put(&fx.top.join("target/rust-toolchain"), "stable\n");
    put(&own(&fx).join("rust-toolchain.toml"), "[toolchain]\n");
    let stderr = runs(&fx, &head, &held);
    assert!(stderr.contains(&differs), "{stderr}");
    assert_eq!(
        stands(&stderr),
        [
            "top/target/pre-push.d/rust-toolchain.toml",
            "top/target/rust-toolchain"
        ],
        "{stderr}"
    );
    fs::remove_dir_all(fx.top.join("target")).expect("the build directory is removed");
    symlink(private.join("volume/target"), fx.top.join("target")).expect("the link is made");
    let physical = fs::canonicalize(&private).expect("the private directory resolves");
    let above = physical.join("volume/.cargo/config.toml");
    directory(above.parent().expect("the file has a parent"), 0o755);
    put(&above, "[alias]\nown = \"version\"\n");
    let stderr = runs(&fx, &head, &held);
    built(&fx, &physical.join("volume/target/tools"));
    assert_eq!(
        stands(&stderr),
        ["private/volume/.cargo/config.toml"],
        "{stderr}"
    );
    assert!(!stderr.contains("the working copy's"), "{stderr}");
}

#[test]
fn a_checkout_whose_top_and_target_its_group_can_write_runs_the_row() {
    let mut fx = Fixture::new();
    let (held, head) = row(&fx);
    if let Some(reason) = overflow_group(&fx.top) {
        eprintln!("skipped: the row passes no group write bit here: {reason}");
        return;
    }
    clear_default_list(&fx.top);
    set_mode(&fx.top, 0o775);
    fx.umask = 0o002;
    let mut expected = vec![
        ("", 0o775),
        ("target", 0o775),
        ("target/tools", 0o775),
        ("target/pre-push.d", 0o700),
    ];
    match unreported(&fx.top) {
        None => {
            let config = fx.top.join(".cargo/config.toml");
            directory(config.parent().expect("the file has a parent"), 0o775);
            put(&config, "[alias]\nown = \"version\"\n");
            set_mode(&config, 0o664);
            expected.extend([(".cargo", 0o775), (".cargo/config.toml", 0o664)]);
        }
        Some(reason) => eprintln!("skipped: the layout's group-writable Cargo entry: {reason}"),
    }
    runs(&fx, &head, &held);
    for (name, expected) in expected {
        assert_eq!(mode(&fx.top.join(name)), expected, "{name}");
    }
}

#[test]
fn a_build_directory_that_cannot_be_made_ends_the_push_with_exit_1_and_its_path() {
    let fx = Fixture::new();
    let (held, head) = row(&fx);
    let target = fx.top.join("target");
    fs::write(&target, "").expect("the file is made");
    let run = fx.push(&[(&head, &held)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    let line = run.stderr.lines().last().expect("the fault has a line");
    assert!(
        line.starts_with(&format!("pre-push-checks: {}", target.display())),
        "{}",
        run.stderr
    );
    assert_eq!(fx.ran(), Vec::<String>::new());
    assert_eq!(fx.worktrees(), 1);
}

#[test]
fn a_target_or_a_build_directory_with_a_write_bit_the_top_lacks_fails_the_row() {
    let fx = Fixture::new();
    let (held, head) = row(&fx);
    set_mode(&fx.top, 0o755);
    let target = fx.top.join("target");
    let tools = target.join("tools");
    directory(&tools, 0o755);
    for (at, wide) in [(&target, 0o775), (&tools, 0o777), (&tools, 0o757)] {
        set_mode(at, wide);
        refused(&fx, &head, &held, &wider(at, &fx.top));
        set_mode(at, 0o755);
        runs(&fx, &head, &held);
    }
    if let Some(reason) = overflow_group(&fx.top) {
        eprintln!(
            "skipped: the arms with a top its group can write, since the row passes no group \
             write bit here: {reason}"
        );
        return;
    }
    set_mode(&fx.top, 0o775);
    set_mode(&target, 0o775);
    set_mode(&tools, 0o775);
    runs(&fx, &head, &held);
    set_mode(&tools, 0o777);
    refused(&fx, &head, &held, &wider(&tools, &fx.top));
    assert_eq!(mode(&tools), 0o777);
}

fn second_group(top: &Path) -> Option<u32> {
    let of_top = fs::metadata(top).expect("the top reads").gid();
    let count = unsafe { libc::getgroups(0, std::ptr::null_mut()) };
    let mut groups = vec![0 as libc::gid_t; usize::try_from(count).ok()?];
    let read = unsafe { libc::getgroups(count, groups.as_mut_ptr()) };
    groups.truncate(usize::try_from(read).ok()?);
    groups.push(unsafe { libc::getegid() });
    groups.into_iter().find(|group| *group != of_top)
}

fn regroup(path: &Path, group: u32, differs: bool, top: &Path) {
    std::os::unix::fs::chown(path, None, Some(group)).expect("the group is set");
    let of = |path: &Path| fs::metadata(path).expect("the path reads").gid();
    assert_eq!(of(path) != of(top), differs, "{}", path.display());
}

#[test]
fn a_target_of_another_group_than_the_top_s_fails_the_row() {
    let fx = Fixture::new();
    let Some(other) = second_group(&fx.top) else {
        eprintln!(
            "skipped: the test's user is in one group, so no directory can get another group \
             than the top's"
        );
        return;
    };
    let (held, head) = row(&fx);
    let target = fx.top.join("target");
    directory(&target.join("tools"), 0o755);
    let own = fs::metadata(&fx.top).expect("the top reads").gid();
    for at in [target.clone(), target.join("tools")] {
        regroup(&at, other, true, &fx.top);
        let reason = format!(
            "another group than that of the checkout's top {} holds {}; give each named path the \
             top's group",
            real(&fx.top).display(),
            real(&at).display()
        );
        refused(&fx, &head, &held, &reason);
        regroup(&at, own, false, &fx.top);
        runs(&fx, &head, &held);
    }
}

#[test]
fn a_top_that_other_users_can_write_fails_the_row() {
    let fx = Fixture::new();
    let (held, head) = row(&fx);
    for wide in [0o777, 0o757, 0o702] {
        set_mode(&fx.top, wide);
        let reason = format!(
            "every user can write the checkout's top {}; clear its write bit for other users",
            real(&fx.top).display()
        );
        refused(&fx, &head, &held, &reason);
    }
    set_mode(&fx.top, 0o775);
    runs(&fx, &head, &held);
}

#[test]
fn a_directory_above_the_top_that_its_group_can_write_fails_the_row() {
    let mut fx = Fixture::new();
    let (held, head) = row(&fx);
    let narrow = overflow_group(&fx.top);
    let (wide, umask) = match &narrow {
        Some(reason) => {
            eprintln!(
                "skipped: the top its group can write, since the row passes no group write bit \
                 here: {reason}; the top is the user's alone in both arms"
            );
            (0o755, 0o022)
        }
        None => (0o775, 0o002),
    };
    let above = fx.temp.join("above");
    fx.top = above.join("top");
    directory(&fx.top, wide);
    fs::write(fx.top.join("Cargo.lock"), "# the checkout's lock\n").expect("the lock is written");
    fx.set("STUB_TOP", fx.top.clone());
    fx.umask = umask;
    set_mode(&above, 0o775);
    refused(&fx, &head, &held, &foreign(&[&above]));
    set_mode(&above, 0o755);
    runs(&fx, &head, &held);
}

#[test]
fn a_linked_target_is_judged_by_the_route_to_it_as_by_its_physical_lineage() {
    let fx = Fixture::new();
    let (held, head) = row(&fx);
    let (_, private) = volumes(&fx);
    let physical = fs::canonicalize(&private).expect("the private directory resolves");
    let target = fx.top.join("target");
    symlink(private.join("volume/target"), &target).expect("the link is made");
    runs(&fx, &head, &held);
    built(&fx, &physical.join("volume/target/tools"));
    set_mode(&fx.top, 0o777);
    let reason = format!(
        "every user can write the checkout's top {}; clear its write bit for other users",
        real(&fx.top).display()
    );
    refused(&fx, &head, &held, &reason);
    set_mode(&fx.top, 0o700);
    fs::remove_file(&target).expect("the link is removed");
    directory(&target, 0o755);
    let build = physical.join("volume/build");
    directory(&build, 0o755);
    symlink(&build, target.join("tools")).expect("the link is made");
    runs(&fx, &head, &held);
    built(&fx, &build);
    assert_eq!(entries(&build), ["pre-push.lock"]);
    set_mode(&physical.join("volume"), 0o775);
    refused(&fx, &head, &held, &foreign(&[&physical.join("volume")]));
    set_mode(&physical.join("volume"), 0o755);
    set_mode(&target, 0o775);
    refused(&fx, &head, &held, &wider(&target, &fx.top));
}

#[test]
fn a_worktree_inside_the_build_directory_fails_the_row() {
    let fx = Fixture::new();
    let (held, head) = row(&fx);
    let target = fx.top.join("target");
    directory(&target, 0o755);
    symlink(".", target.join("tools")).expect("the link is made");
    let stderr = refused_with(&fx, &head, &held);
    let reason = format!(
        "stands inside the build directory {}, where Cargo records a source file by its path; \
         make {} a directory of its own beside pre-push.d\n",
        real(&target).display(),
        target.join("tools").display()
    );
    assert!(stderr.ends_with(&reason), "{stderr}");
    assert!(
        stderr.contains(&format!(
            "failed: {HOST_STOP_RUN}: the worktree {}/kestrike-pre-push-",
            own(&fx).display()
        )),
        "{stderr}"
    );
    fs::remove_file(target.join("tools")).expect("the link is removed");
    runs(&fx, &head, &held);
}

#[test]
fn a_tip_whose_lockfile_is_a_link_fails_the_row_before_cargo_starts() {
    let mut fx = Fixture::new();
    fx.set("STUB_RELOCK", "1");
    let held = fx.commit(&[(HOST_STOP_CASES, ""), ("Cargo.lock", "# the tip's lock\n")]);
    let head = fx.commit(&[(INPUT, "{}\n")]);
    let checkout = fx.top.join("Cargo.lock");
    let before = fs::read(&checkout).expect("the checkout's lock reads");
    runs(&fx, &head, &held);
    assert_eq!(fx.lines(".relocked"), ["# the tip's lock", "# relocked"]);
    assert_eq!(
        fs::read(&checkout).expect("the checkout's lock reads"),
        before
    );
    let linked = fx.link("Cargo.lock", "../../../Cargo.lock");
    refused(
        &fx,
        &linked,
        &held,
        "the tip's Cargo.lock is a link, and Cargo would read the file the link names in place \
         of a lockfile the tip holds",
    );
    assert!(!fx.logged(".relocked").exists());
    assert_eq!(
        fs::read(&checkout).expect("the checkout's lock reads"),
        before
    );
    let dangling = fx.link("Cargo.lock", "../../../absent.lock");
    refused(
        &fx,
        &dangling,
        &held,
        "the tip's Cargo.lock is a link, and Cargo would read the file the link names in place \
         of a lockfile the tip holds",
    );
    assert!(!fx.logged(".relocked").exists());
    assert!(
        fs::symlink_metadata(fx.top.join("absent.lock")).is_err(),
        "the file the link names is not made"
    );
}

#[test]
fn a_cargo_entry_that_cannot_be_read_ends_the_push_with_exit_1_and_its_path() {
    let fx = Fixture::new();
    let (held, head) = row(&fx);
    let cargo = fx.top.join(".cargo");
    symlink(".cargo", &cargo).expect("the link is made");
    fx.clear();
    let run = fx.push(&[(&head, &held)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    let line = run.stderr.lines().last().expect("the fault has a line");
    assert!(
        line.starts_with(&format!(
            "pre-push-checks: {}: ",
            real(&fx.top).join(".cargo/config.toml").display()
        )),
        "{}",
        run.stderr
    );
    assert!(!run.stderr.contains("failed:"), "{}", run.stderr);
    assert_eq!(fx.ran(), Vec::<String>::new());
    assert_eq!(fx.worktrees(), 1);
    assert_eq!(entries(&own(&fx)), Vec::<String>::new());
    fs::remove_file(&cargo).expect("the link is removed");
    runs(&fx, &head, &held);
}

#[test]
fn a_directory_that_only_the_route_to_the_build_directory_passes_is_judged() {
    let fx = Fixture::new();
    let (held, head) = row(&fx);
    let (_, private) = volumes(&fx);
    let physical = fs::canonicalize(&private).expect("the private directory resolves");
    let (hop, build) = (physical.join("hop"), physical.join("build"));
    directory(&hop, 0o755);
    directory(&build, 0o755);
    symlink(&build, hop.join("to-build")).expect("the link is made");
    let target = fx.top.join("target");
    directory(&target, 0o755);
    symlink(hop.join("to-build"), target.join("tools")).expect("the link is made");
    runs(&fx, &head, &held);
    built(&fx, &build);
    assert_eq!(entries(&build), ["pre-push.lock"]);
    set_mode(&hop, 0o775);
    refused(&fx, &head, &held, &foreign(&[&hop]));
    set_mode(&hop, 0o755);
    runs(&fx, &head, &held);
    let open = physical.join("open");
    directory(&open, 0o777);
    symlink(open.join("absent"), build.join("entry")).expect("the link is made");
    runs(&fx, &head, &held);
    built(&fx, &build);
}

#[test]
fn a_build_directory_linked_to_a_name_that_holds_a_brace_fails_the_row() {
    let fx = Fixture::new();
    let (held, head) = row(&fx);
    let (_, private) = volumes(&fx);
    let physical = fs::canonicalize(&private).expect("the private directory resolves");
    let (plain, braced) = (physical.join("build"), physical.join("build{0}"));
    directory(&plain, 0o755);
    directory(&braced, 0o755);
    let target = fx.top.join("target");
    directory(&target, 0o755);
    let tools = target.join("tools");
    symlink(&plain, &tools).expect("the link is made");
    runs(&fx, &head, &held);
    built(&fx, &plain);
    fs::remove_file(&tools).expect("the link is removed");
    symlink(&braced, &tools).expect("the link is made");
    let reason = format!(
        "{} holds a brace, which Cargo reads in a build directory as a template",
        braced.display()
    );
    refused(&fx, &head, &held, &reason);
}

#[test]
fn a_build_directory_whose_resolved_path_is_no_utf_8_fails_the_row() {
    use std::os::unix::ffi::OsStrExt;

    let fx = Fixture::new();
    let (held, head) = row(&fx);
    let (_, private) = volumes(&fx);
    let physical = fs::canonicalize(&private).expect("the private directory resolves");
    let (plain, coded) = (
        physical.join("build"),
        physical.join(std::ffi::OsStr::from_bytes(b"build\xff")),
    );
    directory(&plain, 0o755);
    if let Err(error) = fs::create_dir(&coded) {
        eprintln!("skipped: the file system takes no name outside UTF-8: {error}");
        return;
    }
    set_mode(&coded, 0o755);
    let target = fx.top.join("target");
    directory(&target, 0o755);
    let tools = target.join("tools");
    symlink(&plain, &tools).expect("the link is made");
    runs(&fx, &head, &held);
    built(&fx, &plain);
    fs::remove_file(&tools).expect("the link is removed");
    symlink(&coded, &tools).expect("the link is made");
    let reason = format!(
        "the path of the build directory {}/build\\udcff is no UTF-8 text, which Cargo requires \
         of a build directory; link {} to a directory whose path is UTF-8",
        physical.display(),
        tools.display()
    );
    refused(&fx, &head, &held, &reason);
    assert_eq!(entries(&coded), ["pre-push.lock"]);
}

fn unallowed(paths: &[&Path], top: &Path) -> String {
    let named: Vec<String> = paths
        .iter()
        .map(|path| real(path).display().to_string())
        .collect();
    format!(
        "its group can write {}, and the row passes a group's write bit on a Cargo or rustup entry \
         only where the entry is your own file with one link or your own directory, has the group \
         of the checkout's top {} and no access list, and is reached from the top through no link \
         and no mount point, under a top that gives that group write and search access, is not \
         sticky and has no access list; clear the group write bit of each named path",
        named.join(", "),
        real(top).display()
    )
}

fn barred(top: &Path) -> String {
    format!(
        "the checkout's top {} gives its group write access and is sticky or gives that group no \
         search access; clear the sticky bit and give the group search access, or clear the \
         group's write bit",
        real(top).display()
    )
}

/// `.cargo` gets mode 0775 and its `config.toml` mode 0664, the modes a clone under a umask of 002
/// gives them.
fn entries_layout(fx: &Fixture) -> (PathBuf, PathBuf) {
    let cargo = fx.top.join(".cargo");
    let config = cargo.join("config.toml");
    directory(&cargo, 0o775);
    put(&config, "[alias]\nown = \"version\"\n");
    set_mode(&config, 0o664);
    (cargo, config)
}

#[test]
fn a_group_writable_cargo_entry_passes_only_under_a_top_that_gives_its_group_write_and_search() {
    let fx = Fixture::new();
    let (held, head) = row(&fx);
    if let Some(reason) = unreported(&fx.top) {
        eprintln!("skipped: the row gives no entry its group's write bit here: {reason}");
        return;
    }
    let (cargo, config) = entries_layout(&fx);
    set_mode(&fx.top, 0o755);
    refused(&fx, &head, &held, &unallowed(&[&cargo, &config], &fx.top));
    set_mode(&fx.top, 0o775);
    runs(&fx, &head, &held);
    set_mode(&fx.top, 0o2775);
    runs(&fx, &head, &held);
    for mode in [0o1775, 0o765] {
        set_mode(&fx.top, mode);
        let reason = format!(
            "{}; also, {}",
            barred(&fx.top),
            unallowed(&[&cargo, &config], &fx.top)
        );
        refused(&fx, &head, &held, &reason);
    }
    set_mode(&cargo, 0o755);
    set_mode(&config, 0o644);
    refused(&fx, &head, &held, &barred(&fx.top));
    set_mode(&fx.top, 0o755);
    runs(&fx, &head, &held);
    set_mode(&fx.top, 0o775);
    set_mode(&own(&fx), 0o770);
    fx.clear();
    let run = fx.push(&[(&head, &held)]);
    assert_eq!(run.code, Some(2), "{}", run.stderr);
    assert!(
        run.stderr.ends_with(&format!(
            "pre-push: the worktree directory {} is writable by its group or by other users; \
             remove it with no push of this checkout running, and the next push makes it\n",
            own(&fx).display()
        )),
        "{}",
        run.stderr
    );
    assert_eq!(fx.ran(), Vec::<String>::new());
    set_mode(&own(&fx), 0o700);
    runs(&fx, &head, &held);
}

#[test]
fn a_group_writable_cargo_entry_gets_no_allowance_where_one_of_its_conditions_fails() {
    let fx = Fixture::new();
    let (held, head) = row(&fx);
    if let Some(reason) = unreported(&fx.top) {
        eprintln!("skipped: the row gives no entry its group's write bit here: {reason}");
        return;
    }
    let (_, config) = entries_layout(&fx);
    set_mode(&fx.top, 0o775);
    runs(&fx, &head, &held);
    set_mode(&config, 0o666);
    refused(&fx, &head, &held, &foreign(&[&config]));
    set_mode(&config, 0o664);
    runs(&fx, &head, &held);
    let second = fx.top.join("second-name");
    fs::hard_link(&config, &second).expect("the second link is made");
    refused(&fx, &head, &held, &unallowed(&[&config], &fx.top));
    fs::remove_file(&second).expect("the second link is removed");
    runs(&fx, &head, &held);
    let above = fx.temp.join("rust-toolchain.toml");
    put(&above, "[toolchain]\n");
    set_mode(&above, 0o664);
    refused(&fx, &head, &held, &foreign(&[&above]));
    set_mode(&above, 0o644);
    runs(&fx, &head, &held);
    fs::remove_file(&above).expect("the entry above the top is removed");
    let outside = fx.temp.join("outside.toml");
    put(&outside, "[toolchain]\n");
    let entry = fx.top.join("rust-toolchain.toml");
    symlink(&outside, &entry).expect("the link is made");
    refused(&fx, &head, &held, &linked(&entry));
    set_mode(&fx.top, 0o755);
    set_mode(&config, 0o644);
    set_mode(config.parent().expect("the file has a parent"), 0o755);
    runs(&fx, &head, &held);
    set_mode(&fx.top, 0o775);
    set_mode(config.parent().expect("the file has a parent"), 0o775);
    set_mode(&config, 0o664);
    fs::remove_file(&entry).expect("the link is removed");
    symlink("absent.toml", &entry).expect("the link is made");
    refused(&fx, &head, &held, &linked(&entry));
    fs::remove_file(&entry).expect("the link is removed");
    put(&entry, "[toolchain]\n");
    set_mode(&entry, 0o664);
    runs(&fx, &head, &held);
    fs::remove_file(&entry).expect("the plain file is removed");
    let listed = std::process::Command::new("setfacl")
        .args(["-m", "u:0:rw"])
        .arg(&config)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .output();
    match listed {
        Ok(done) if done.status.success() => {
            refused(&fx, &head, &held, &unallowed(&[&config], &fx.top));
            let cleared = std::process::Command::new("setfacl")
                .arg("-b")
                .arg(&config)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::piped())
                .output()
                .expect("setfacl starts");
            assert!(
                cleared.status.success(),
                "{}",
                String::from_utf8_lossy(&cleared.stderr)
            );
            set_mode(&config, 0o664);
            runs(&fx, &head, &held);
        }
        Ok(done) => eprintln!(
            "skipped: the file system takes no access list: {}",
            String::from_utf8_lossy(&done.stderr).trim()
        ),
        Err(error) => eprintln!("skipped: setfacl does not start: {error}"),
    }
    match second_group(&fx.top) {
        Some(other) => {
            let own = fs::metadata(&fx.top).expect("the top reads").gid();
            regroup(&config, other, true, &fx.top);
            set_mode(&config, 0o664);
            refused(&fx, &head, &held, &unallowed(&[&config], &fx.top));
            set_mode(&config, 0o644);
            runs(&fx, &head, &held);
            regroup(&config, own, false, &fx.top);
            set_mode(&config, 0o664);
        }
        None => eprintln!(
            "skipped: the test's user is in one group, so no entry can get another group than \
             the top's"
        ),
    }
    if fs::metadata(&fx.top).expect("the top reads").uid() == 0 {
        std::os::unix::fs::chown(&config, Some(1), None).expect("the owner is set");
        refused(&fx, &head, &held, &foreign(&[&config]));
    } else {
        eprintln!("skipped: the test's user cannot give an entry to another user");
    }
}
