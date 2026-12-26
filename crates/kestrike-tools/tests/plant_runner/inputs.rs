//! The checks outside the store, in their order: the Git variables, the invoking directory and its
//! checkout, the head commit, the score's directories, `Cargo.lock`, the `campaign` binary and the work
//! directory; the failures
//! outside a plant; and a run's checked inputs. Each refusal leaves no path made and `git status` as it
//! was.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use kestrike_tools::json::Integer;
use kestrike_tools::ownership::foreign_toolchain_paths;
use kestrike_tools::plants::{Outcome, prepare};
use kestrike_tools::python::hexdigest;
use kestrike_tools::text::Text;

use super::repository::{
    CAMPAIGN, Call, Change, LOCK, Repository, chmod, executable, git_in, is_root, patch,
    private_dir, shown, write,
};

const VARIABLES: [&str; 5] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
];
const NO_LOCK: &str = "rejected: the checkout holds no readable Cargo.lock (no regular file); restore the \
                       one the head tracks, or build once where it tracks none, so every archive of \
                       the run shares one resolution of the dependencies";

fn redirect(names: &str) -> String {
    format!(
        "rejected: {names} would point the run's Git commands at another repository or index; unset them"
    )
}

/// Each Git variable that redirects Git is refused while set, an empty value included, and the set ones
/// are named in a fixed order; the refusal comes before the invoking directory is judged.
#[test]
fn each_git_variable_is_refused_before_the_checkout() {
    let repository = Repository::new();
    for name in VARIABLES {
        let call = repository.call(&[]).set(name, "");
        assert_eq!(repository.refused(&call), redirect(name));
    }
    let mut call = repository.call(&[]).here(&repository.tmp);
    for name in VARIABLES.iter().rev() {
        call = call.set(name, repository.scratch.as_os_str());
    }
    assert_eq!(repository.refused(&call), redirect(&VARIABLES.join(", ")));
}

/// A directory outside every checkout and a checkout without a commit are refused.
#[test]
fn the_invoking_directory_lies_in_a_checkout_with_a_head_commit() {
    let repository = Repository::new();
    let call = repository.call(&[]).here(&repository.tmp);
    assert_eq!(
        repository.refused(&call),
        "rejected: the invoking directory is outside a Git checkout"
    );
    let empty = repository.scratch.join("empty");
    private_dir(&empty);
    let init = std::process::Command::new("git")
        .args(["init", "--quiet"])
        .arg(&empty)
        .env_clear()
        .envs(repository.env())
        .status()
        .expect("git starts");
    assert!(init.success());
    let call = repository.call(&[]).here(&empty);
    assert_eq!(
        repository.refused(&call),
        "rejected: the checkout names no HEAD commit"
    );
}

/// An invoking directory that cannot be read is a failure outside a plant, after the Git variables.
#[test]
fn an_unreadable_invoking_directory_is_a_failure() {
    let repository = Repository::new();
    let gone = || Err(io::Error::from_raw_os_error(libc::ENOENT));
    let Outcome::Failed(reason) = prepare(&repository.top, &[], repository.env(), gone()) else {
        panic!("an unreadable directory fails");
    };
    assert_eq!(
        reason.to_string(),
        "the invoking directory cannot be read: No such file or directory (os error 2)"
    );
    let mut env = repository.env();
    env.push((OsString::from("GIT_DIR"), OsString::from("x")));
    let Outcome::Rejected(reason) = prepare(&repository.top, &[], env, gone()) else {
        panic!("the variable is refused first");
    };
    assert_eq!(format!("rejected: {reason}"), redirect("GIT_DIR"));
}

/// `Cargo.lock` missing, a link, a directory or a FIFO has no regular file; one the user cannot read
/// names the operating system's text.
#[test]
fn cargo_lock_is_a_readable_regular_file() {
    let lock = |repository: &Repository| repository.path("Cargo.lock");
    let rows: [(&str, Change); 4] = [
        ("missing", &|r| fs::remove_file(lock(r)).expect("removed")),
        ("a link", &|r| {
            let kept = r.scratch.join("Cargo.lock");
            fs::rename(lock(r), &kept).expect("moved");
            symlink(&kept, lock(r)).expect("linked");
        }),
        ("a directory", &|r| {
            fs::remove_file(lock(r)).expect("removed");
            fs::create_dir(lock(r)).expect("made");
        }),
        ("a FIFO", &|r| {
            fs::remove_file(lock(r)).expect("removed");
            let made = std::process::Command::new("mkfifo").arg(lock(r)).status();
            assert!(made.is_ok_and(|status| status.success()), "mkfifo runs");
        }),
    ];
    for (state, change) in rows {
        let repository = Repository::new();
        change(&repository);
        assert_eq!(
            repository.refused(&repository.call(&[])),
            NO_LOCK,
            "{state}"
        );
    }
    if !is_root() {
        let repository = Repository::new();
        chmod(&lock(&repository), 0o000);
        assert_eq!(
            repository.refused(&repository.call(&[])),
            NO_LOCK.replace("(no regular file)", "(Permission denied)")
        );
    }
}

/// `--campaign` with a `/` is that path from the invoking directory; any other value is looked up in
/// `PATH`, where an empty entry is the invoking directory; with `PATH` unset, and for a value
/// that names no file the user may execute, no binary is found.
#[test]
fn campaign_names_a_file_the_user_may_execute() {
    let repository = Repository::new();
    write(&repository.scratch.join("notes"), "notes\n");
    chmod(&repository.scratch.join("notes"), 0o644);
    let none = |value: &str| format!("rejected: no campaign binary at {value}");
    let rows = [
        (repository.call(&["--campaign", "nothing"]), none("nothing")),
        (
            repository.call(&["--campaign", "../notes"]),
            none("../notes"),
        ),
        (repository.call(&["--campaign", "../bin"]), none("../bin")),
        (repository.call(&["--campaign", ""]), none("")),
    ];
    for (call, expected) in rows {
        assert_eq!(repository.refused(&call), expected, "{:?}", call.args);
    }
    if ["/bin/git", "/usr/bin/git"]
        .iter()
        .any(|git| Path::new(git).exists())
    {
        let call = repository.call(&[]).unset("PATH");
        assert_eq!(repository.refused(&call), none("campaign"));
    } else {
        eprintln!("the unset PATH row did not run: Git lies off the C library's default path");
    }
    let sealed = repository.bin.join("sealed");
    write(&sealed, CAMPAIGN);
    chmod(&sealed, 0o111);
    if !is_root() {
        assert_eq!(
            repository.refused(&repository.call(&["--campaign", "sealed"])),
            format!(
                "rejected: the campaign binary cannot be read: {}: Permission denied (os error 13)",
                shown(&sealed)
            )
        );
    }
}

/// A found `campaign` is resolved through its links and hashed; `PATH`'s empty entry names the invoking
/// directory, and an entry whose file the user may not execute is passed over.
#[test]
fn campaign_is_resolved_and_hashed() {
    let repository = Repository::new();
    let campaign = repository.bin.join("campaign");
    symlink("campaign", repository.bin.join("linked")).expect("linked");
    let runs = |call: &Call| match repository.prepare(call) {
        Outcome::Run(inputs) => (
            inputs.campaign().to_path_buf(),
            inputs.campaign_sha256().to_owned(),
        ),
        other => panic!("{:?} runs, not {other:?}", call.args),
    };
    let digest = "306c6ca7407560340797866e077e053627ad409277d1b9da58106fce4cf717cb".to_owned();
    let first = repository.scratch.join("first");
    private_dir(&first);
    write(&first.join("campaign"), "not executable\n");
    chmod(&first.join("campaign"), 0o644);
    let mut path = first.into_os_string();
    path.push(":");
    path.push(repository.bin.as_os_str());
    path.push(":");
    path.push(std::env::var_os("PATH").unwrap_or_default());
    let passed = runs(&repository.call(&[]).set("PATH", &path));
    assert_eq!(
        passed,
        (campaign.clone(), digest.clone()),
        "a file the user may not execute is passed over"
    );
    assert_eq!(
        runs(&repository.call(&["--campaign", "linked"])),
        (campaign.clone(), digest.clone())
    );
    assert_eq!(
        runs(&repository.call(&["--campaign", "../bin/linked"])),
        (campaign, digest.clone())
    );
    let local = repository.path("campaign");
    executable(&local, "#!/bin/sh\nexit 1\n");
    let mut path = OsString::from(":");
    path.push(std::env::var_os("PATH").unwrap_or_default());
    let found = runs(&repository.call(&[]).set("PATH", &path));
    let mut twice = repository.call(&[]);
    twice
        .env
        .push((OsString::from("PATH"), OsString::from("/nonexistent")));
    assert_eq!(
        runs(&twice).0,
        repository.bin.join("campaign"),
        "the first of two PATH variables is read and passed to Git"
    );
    assert_eq!(found, (local, hexdigest(b"#!/bin/sh\nexit 1\n")));
    let large = repository.bin.join("large");
    let text = format!("#!/bin/sh\nexit 0\n{}", "#".repeat(3 << 19));
    executable(&large, &text);
    let summed = std::process::Command::new("sha256sum")
        .arg(&large)
        .output()
        .expect("sha256sum starts");
    let summed = String::from_utf8(summed.stdout).expect("UTF-8");
    let summed = summed.split(' ').next().expect("a digest").to_owned();
    assert_eq!(
        runs(&repository.call(&["--campaign", "large"])),
        (large, summed)
    );
}

fn foreign(parent: &Path) -> String {
    let found = foreign_toolchain_paths(parent).expect("the ancestors stat");
    let shown: Vec<String> = found.iter().map(|path| shown(path)).collect();
    shown.join(", ")
}

const CHOSEN_WAY: &str = "choose a work directory under a directory only you control";
const DEFAULT_WAY: &str =
    "pass --work DIR or set TMPDIR, naming a directory only you control on xfs or journaled ext4";

fn shared(names: &str, way: &str) -> String {
    format!(
        "rejected: another user owns or can write {names}, and so can configure Cargo in the run's \
         worktrees; {way}"
    )
}

/// The work directory must be new, outside the checkout, and under ancestors only this user or root owns
/// and can write; `TMPDIR`, read as given from the invoking directory, or `/tmp` when it is unset or empty,
/// holds the default one. A relative `TMPDIR` names a directory under the invoking directory, and the
/// checks refuse it there. The `/tmp` rows run where another user can write `/tmp`.
#[test]
fn the_work_directory_is_new_private_and_outside_the_checkout() {
    let repository = Repository::new();
    let shared_dir = repository.scratch.join("shared");
    private_dir(&shared_dir);
    chmod(&shared_dir, 0o777);
    let top = shown(&repository.top);
    let inside =
        |place: &str| format!("rejected: the work directory {place} lies inside the checkout");
    let tmp = shown(&repository.tmp);
    let rows = [
        (
            repository.call(&["--work", &tmp]),
            format!("rejected: the work directory: {tmp}: File exists (os error 17)"),
        ),
        (repository.call(&["--work", "."]), inside(&top)),
        (repository.call(&["--work", ""]), inside(&top)),
        (
            repository.call(&["--work", "w"]),
            inside(&format!("{top}/w")),
        ),
        (
            repository.call(&["--work", "a/../../checkout/b"]),
            inside(&format!("{top}/b")),
        ),
        (
            repository.call(&[]).set("TMPDIR", "rel"),
            inside(&format!("{top}/rel")),
        ),
        (
            repository.call(&["--work", &format!("{}/x/w", shown(&shared_dir))]),
            shared(&shown(&shared_dir), CHOSEN_WAY),
        ),
        (
            repository.call(&[]).set("TMPDIR", &shared_dir),
            shared(&shown(&shared_dir), DEFAULT_WAY),
        ),
    ];
    for (call, expected) in rows {
        assert_eq!(repository.refused(&call), expected, "{:?}", call.env.last());
    }
    let configured = repository.scratch.join("configured");
    private_dir(&configured.join(".cargo"));
    let config = configured.join(".cargo/config.toml");
    write(&config, "[build]\n");
    chmod(&config, 0o664);
    for (call, way) in [
        (
            repository.call(&["--work", &shown(&configured.join("w"))]),
            CHOSEN_WAY,
        ),
        (repository.call(&[]).set("TMPDIR", &configured), DEFAULT_WAY),
    ] {
        assert_eq!(repository.refused(&call), shared(&shown(&config), way));
    }
    let missing = repository.scratch.join("missing");
    let reason = repository.refused(&repository.call(&[]).set("TMPDIR", &missing));
    let prefix = format!(
        "rejected: the work directory: {}/plant-runner-",
        shown(&missing)
    );
    let letters = reason
        .strip_prefix(&prefix)
        .and_then(|rest| rest.strip_suffix(": No such file or directory (os error 2)"))
        .unwrap_or_else(|| panic!("{reason}"));
    assert_eq!(letters.len(), 8, "{reason}");
    let open = fs::metadata("/tmp").is_ok_and(|tmp| tmp.permissions().mode() & 0o002 != 0);
    if !open {
        eprintln!("the /tmp rows did not run: no other user can write /tmp here");
        return;
    }
    let tmp = foreign(Path::new("/tmp"));
    assert!(tmp.starts_with("/tmp"), "{tmp}");
    for call in [
        repository.call(&[]).unset("TMPDIR"),
        repository.call(&[]).set("TMPDIR", ""),
    ] {
        assert_eq!(repository.refused(&call), shared(&tmp, DEFAULT_WAY));
    }
}

/// Missing ancestors of `--work` are made with no bit for the group or others, and stay when the work
/// directory itself cannot be made; the parent's links are resolved.
#[test]
fn missing_ancestors_are_made_private_and_links_resolved() {
    let repository = Repository::new();
    let made = repository.scratch.join("made");
    let long = made.join("n".repeat(300));
    let Outcome::Rejected(reason) =
        repository.prepare(&repository.call(&["--work", &shown(&long)]))
    else {
        panic!("a name past the limit is refused");
    };
    assert_eq!(
        reason.to_string(),
        format!(
            "the work directory: {}: File name too long (os error 36)",
            shown(&long)
        )
    );
    let mode = fs::metadata(&made)
        .expect("the ancestor stays")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o700, "{mode:o}");
    let real = repository.scratch.join("real");
    private_dir(&real);
    symlink(&real, repository.scratch.join("linked")).expect("linked");
    let rows: [(PathBuf, PathBuf); 3] = [
        (
            repository.scratch.join("new/a/b"),
            repository.scratch.join("new/a/b"),
        ),
        (repository.scratch.join("linked/w"), real.join("w")),
        (repository.top.join("../w2"), repository.scratch.join("w2")),
    ];
    for (given, expected) in rows {
        let Outcome::Run(inputs) =
            repository.prepare(&repository.call(&["--work", &shown(&given)]))
        else {
            panic!("{} runs", given.display());
        };
        assert_eq!(inputs.work(), expected);
        for made in expected
            .ancestors()
            .take_while(|made| made.starts_with(&repository.scratch))
        {
            let mode = fs::metadata(made).expect("made").permissions().mode();
            assert_eq!(mode & 0o777, 0o700, "{}: {mode:o}", made.display());
        }
    }
}

/// An ancestor of the work directory whose `stat` fails for want of permission is a failure outside a
/// plant.
#[test]
fn an_unreadable_ancestor_is_a_failure() {
    if is_root() {
        return;
    }
    let repository = Repository::new();
    let locked = repository.scratch.join("locked");
    private_dir(&locked);
    chmod(&locked, 0o000);
    let work = locked.join("inner/w");
    assert_eq!(
        repository.refused(&repository.call(&["--work", &shown(&work)])),
        format!(
            "failed: an ancestor of the work directory cannot be read: {}: Permission denied (os error 13)",
            shown(&locked.join("inner"))
        )
    );
}

/// `standin` puts a `git` first on `PATH` that exits `code`, after printing `out`, when its arguments hold
/// the word `when`, and runs the host's Git otherwise.
fn standin(repository: &Repository, when: &str, out: &str, code: u8) -> Call {
    let real = std::process::Command::new("sh")
        .args(["-c", "command -v git"])
        .output()
        .expect("sh starts");
    let real = String::from_utf8(real.stdout)
        .expect("UTF-8")
        .trim()
        .to_owned();
    let dir = repository.scratch.join(format!(
        "standin{}{}",
        when.trim_start_matches('-'),
        out.len()
    ));
    private_dir(&dir);
    executable(
        &dir.join("git"),
        &format!(
            "#!/bin/sh\nfor arg; do [ \"$arg\" = '{when}' ] && {{ printf '{out}'; exit {code}; }}; done\n\
             exec '{real}' \"$@\"\n"
        ),
    );
    let mut path = dir.into_os_string();
    path.push(":");
    path.push(
        repository
            .env()
            .iter()
            .find(|(name, _)| name == "PATH")
            .expect("PATH")
            .1
            .clone(),
    );
    repository.call(&[]).set("PATH", path)
}

/// A checked `git status` that exits nonzero, Git output that is no UTF-8 and a Git that cannot start,
/// `PATH` empty included, are failures outside a plant; a store `HEAD` cannot list, and a patch whose
/// `git apply --numstat` fails with no error output, are refused.
#[test]
fn git_failures_outside_a_plant() {
    let repository = Repository::new();
    let rows = [
        (
            standin(&repository, "status", "", 5),
            "failed: `git status` exited 5".to_owned(),
        ),
        (
            standin(&repository, "--name-only", "", 5),
            "rejected: the plant store of HEAD cannot be listed: `git ls-tree` exited 5".to_owned(),
        ),
        (
            standin(&repository, "--show-toplevel", "\\377\\n", 0),
            "failed: `git rev-parse` wrote output that is no UTF-8".to_owned(),
        ),
        (
            repository.call(&[]).set("PATH", &repository.bin),
            "failed: git cannot be started: No such file or directory (os error 2)".to_owned(),
        ),
        (
            repository.call(&[]).set("PATH", ""),
            "failed: git cannot be started: No such file or directory (os error 2)".to_owned(),
        ),
        (
            standin(&repository, "--numstat", "", 1),
            "rejected: alpha: plant.patch is no patch: it changes no path".to_owned(),
        ),
        (
            standin(&repository, "--numstat", "1\\t1\\tsrc/lib.rs\\n", 1),
            "rejected: alpha: plant.patch is no patch: it changes no path".to_owned(),
        ),
    ];
    for (call, expected) in rows {
        assert_eq!(repository.refused(&call), expected);
    }
}

/// A Git read of a plant that fails is taken as its answer: a `git cat-file` that exits nonzero reads as a
/// store that differs from `HEAD`, and a `git apply --summary` that exits nonzero with no output passes the
/// patch as changing contents alone.
#[test]
fn a_failed_read_of_a_plant_counts_as_its_answer() {
    let repository = Repository::new();
    assert_eq!(
        repository.refused(&standin(&repository, "cat-file", "", 128)),
        "rejected: the plant store differs from HEAD at verification/plants/alpha/plant.json; commit the \
         plants first"
    );
    let Outcome::Run(inputs) = repository.prepare(&standin(&repository, "--summary", "", 128))
    else {
        panic!("a failed summary passes the patch");
    };
    assert_eq!(inputs.plants().len(), 2);
}

/// The `git ls-tree` row of a plant file is read for its mode, type and object, and its path is taken to
/// be the one asked for: a row of mode 100644, type blob and the file's own object under another path
/// passes the plant.
#[test]
fn a_plant_file_row_under_another_path_passes() {
    let repository = Repository::new();
    let object = repository.git(&["rev-parse", "HEAD:verification/plants/alpha/plant.json"]);
    let row = format!(
        "100644 blob {}\\tverification/plants/other/plant.json\\000",
        object.trim()
    );
    let call = standin(&repository, "verification/plants/alpha/plant.json", &row, 0);
    let Outcome::Run(inputs) = repository.prepare(&call) else {
        panic!("a row under another path passes the plant");
    };
    assert_eq!(inputs.plants().len(), 2);
}

/// Of two faults at once the earlier check names its own: the store before `Cargo.lock`, and
/// `Cargo.lock` before the `campaign` binary.
#[test]
fn the_store_comes_before_the_lock_and_the_lock_before_the_campaign() {
    let repository = Repository::new();
    repository.write("verification/plants/notes.txt", "notes\n");
    fs::remove_file(repository.path("Cargo.lock")).expect("removed");
    assert_eq!(
        repository.refused(&repository.call(&["--campaign", "nothing"])),
        "rejected: the plant store differs from HEAD at verification/plants/notes.txt; commit the plants \
         first"
    );
    fs::remove_file(repository.path("verification/plants/notes.txt")).expect("removed");
    assert_eq!(
        repository.refused(&repository.call(&["--campaign", "nothing"])),
        NO_LOCK
    );
}

fn no_score_directory(place: &Path, kind: &str) -> String {
    format!(
        "rejected: {}",
        super::repository::no_score_directory(place, kind)
    )
}

/// The test expects the refusal to name either path for a link, dangling link, or regular file. It
/// tests a FIFO only at `target`. A file or link at `plants` behind a `target` link leaves `target` as
/// the reported path. A lookup through a link whose referent is a name of 300 bytes fails with
/// `ENAMETOOLONG`, which the checks report as a failure, so the last two rows pass only where the
/// check reads the link's own entry.
#[test]
fn the_score_s_directories_are_no_links_and_no_other_entries() {
    let fifo = |path: PathBuf| {
        let made = std::process::Command::new("mkfifo").arg(path).status();
        assert!(made.is_ok_and(|status| status.success()), "mkfifo runs");
    };
    let long = "n".repeat(300);
    let rows: [(&str, &str, Change); 11] = [
        ("target", "a link", &|r| {
            symlink(&r.tmp, r.path("target")).expect("linked");
        }),
        ("target", "a link", &|r| {
            symlink(r.scratch.join("nowhere"), r.path("target")).expect("linked");
        }),
        ("target", "no directory", &|r| r.write("target", "a file\n")),
        ("target", "no directory", &|r| fifo(r.path("target"))),
        ("target/plants", "a link", &|r| {
            private_dir(&r.path("target"));
            symlink(&r.tmp, r.path("target/plants")).expect("linked");
        }),
        ("target/plants", "a link", &|r| {
            private_dir(&r.path("target"));
            symlink(r.scratch.join("nowhere"), r.path("target/plants")).expect("linked");
        }),
        ("target/plants", "no directory", &|r| {
            r.write("target/plants", "a file\n");
        }),
        ("target", "a link", &|r| {
            write(&r.tmp.join("plants"), "a file behind the link\n");
            symlink(&r.tmp, r.path("target")).expect("linked");
        }),
        ("target", "a link", &|r| {
            symlink(&r.bin, r.tmp.join("plants")).expect("linked");
            symlink(&r.tmp, r.path("target")).expect("linked");
        }),
        ("target", "a link", &|r| {
            symlink(&long, r.path("target")).expect("linked");
        }),
        ("target/plants", "a link", &|r| {
            private_dir(&r.path("target"));
            symlink(&long, r.path("target/plants")).expect("linked");
        }),
    ];
    for (place, kind, change) in rows {
        let repository = Repository::new();
        change(&repository);
        assert_eq!(
            repository.refused(&repository.call(&[])),
            no_score_directory(&repository.path(place), kind),
            "{place} {kind}"
        );
    }
}

/// A checkout without `target`, with `target` alone and with `target/plants` passes the check, which
/// returns the checkout path `target/plants/score.json` and preserves both directories' existence and
/// the checkout status.
#[test]
fn an_absent_score_directory_passes_and_the_checks_make_none() {
    for made in ["", "target", "target/plants"] {
        let repository = Repository::new();
        fs::create_dir_all(repository.path(made)).expect("made");
        let status = repository.status();
        let Outcome::Run(inputs) = repository.prepare(&repository.call(&[])) else {
            panic!("{made:?} passes");
        };
        assert_eq!(inputs.score(), repository.path("target/plants/score.json"));
        assert_eq!(repository.path("target").exists(), !made.is_empty());
        assert_eq!(
            repository.path("target/plants").exists(),
            made == "target/plants"
        );
        assert_eq!(repository.status(), status);
    }
}

/// When faults coexist, the check reports a store mismatch or an unknown `--plant` before a
/// score-directory fault, and a score-directory fault before a missing `Cargo.lock` and before a
/// missing `campaign` binary.
#[test]
fn the_score_s_directory_comes_after_the_store_and_before_the_lock() {
    for place in ["target", "target/plants"] {
        let repository = Repository::new();
        let linked = repository.path(place);
        if place == "target/plants" {
            private_dir(&repository.path("target"));
        }
        symlink(&repository.tmp, &linked).expect("linked");
        let absent = ["--campaign", "nothing"];
        assert_eq!(
            repository.refused(&repository.call(&["--campaign", "nothing", "--plant", "zeta"])),
            "rejected: no plant named zeta",
            "{place}"
        );
        repository.write("verification/plants/notes.txt", "notes\n");
        assert_eq!(
            repository.refused(&repository.call(&absent)),
            "rejected: the plant store differs from HEAD at verification/plants/notes.txt; commit the \
             plants first",
            "{place}"
        );
        fs::remove_file(repository.path("verification/plants/notes.txt")).expect("removed");
        assert_eq!(
            repository.refused(&repository.call(&absent)),
            no_score_directory(&linked, "a link"),
            "{place}: ahead of the campaign binary"
        );
        fs::remove_file(repository.path("Cargo.lock")).expect("removed");
        assert_eq!(
            repository.refused(&repository.call(&absent)),
            no_score_directory(&linked, "a link"),
            "{place}: ahead of the lock"
        );
        fs::remove_file(&linked).expect("unlinked");
        assert_eq!(
            repository.refused(&repository.call(&absent)),
            NO_LOCK,
            "{place}"
        );
    }
}

/// A `target` the process cannot search hides the entry of `target/plants`: the check fails outside a
/// plant with the operating system's error, makes no path and leaves `git status` as it was. The case
/// probes `target/plants` with `fs::symlink_metadata` and runs the assertion only on
/// `PermissionDenied`. Other results trigger a diagnostic and an early return, as for root.
#[test]
fn a_score_directory_whose_entry_cannot_be_read_is_a_failure() {
    let repository = Repository::new();
    let plants = repository.path("target/plants");
    private_dir(&repository.path("target"));
    chmod(&repository.path("target"), 0o000);
    let denied = fs::symlink_metadata(&plants)
        .is_err_and(|error| error.kind() == io::ErrorKind::PermissionDenied);
    if !denied {
        eprintln!("the unsearchable row did not run: this process searches a directory of mode 0");
        return;
    }
    assert_eq!(
        repository.refused(&repository.call(&[])),
        format!(
            "failed: the score's directory cannot be tested: {}: Permission denied (os error 13)",
            shown(&plants)
        )
    );
}

/// The checks read objects as their names hash: a replacement of `alpha`'s record in `refs/replace` changes
/// nothing they compare.
#[test]
fn a_replaced_object_is_not_read() {
    let repository = Repository::new();
    let original = repository.git(&["rev-parse", "HEAD:verification/plants/alpha/plant.json"]);
    let other = repository.scratch.join("other.json");
    write(&other, "{}\n");
    let replacement = repository.git(&["hash-object", "-w", other.to_str().expect("UTF-8")]);
    repository.git(&["replace", original.trim(), replacement.trim()]);
    let Outcome::Run(inputs) = repository.prepare(&repository.call(&[])) else {
        panic!("the replacement is not read");
    };
    assert_eq!(inputs.plants().len(), 2);
}

/// A run's inputs: the resolved top from a directory below it through a link, the head commit, the
/// plants with their records and patches, `Cargo.lock`'s bytes, the resolved and hashed `campaign`, the
/// options, the score's path, the environment with `GIT_NO_REPLACE_OBJECTS=1`, and a new private work
/// directory under `TMPDIR`.
#[test]
fn a_run_holds_every_checked_input() {
    let repository = Repository::new();
    let link = repository.scratch.join("link");
    symlink(&repository.top, &link).expect("linked");
    let call = repository
        .call(&["--plant", "alpha"])
        .here(link.join("src"));
    let Outcome::Run(inputs) = repository.prepare(&call) else {
        panic!("the run's inputs check");
    };
    assert_eq!(inputs.top(), repository.top);
    assert_eq!(inputs.head(), repository.head());
    let [alpha] = inputs.plants() else {
        panic!("one plant is selected");
    };
    assert_eq!(alpha.id(), &Text::from("alpha"));
    assert_eq!(alpha.row(), &Integer::from(7u64));
    assert_eq!(alpha.files(), [&Text::from("src/lib.rs")]);
    assert_eq!(
        alpha.expected(),
        [&Text::from("smoke"), &Text::from("crash-loop")]
    );
    assert_eq!(alpha.restores(), &Text::from("the defect the fix removed"));
    assert_eq!(alpha.proof(), &Text::from("tests::the_proof"));
    assert_eq!(alpha.miss_cause(), None);
    let fix: Vec<String> = alpha
        .fix()
        .iter()
        .map(|(name, _)| name.to_string())
        .collect();
    assert_eq!(fix, ["commit"]);
    assert_eq!(alpha.patch(), patch("src/lib.rs").as_bytes());
    assert_eq!(inputs.lock(), LOCK.as_bytes());
    assert_eq!(inputs.campaign(), repository.bin.join("campaign"));
    assert_eq!(inputs.campaign_sha256(), hexdigest(CAMPAIGN.as_bytes()));
    assert_eq!(inputs.score(), repository.path("target/plants/score.json"));
    let replace = inputs
        .env()
        .iter()
        .find(|(name, _)| name == "GIT_NO_REPLACE_OBJECTS");
    assert_eq!(
        replace.map(|(_, value)| value.as_os_str()),
        Some("1".as_ref())
    );
    let work = inputs.work();
    assert_eq!(work.parent(), Some(repository.tmp.as_path()));
    let name = work
        .file_name()
        .and_then(|name| name.to_str())
        .expect("a UTF-8 name");
    let letters = name.strip_prefix("plant-runner-").expect("the prefix");
    assert_eq!(letters.len(), 8, "{name}");
    let mode = fs::metadata(work).expect("made").permissions().mode();
    assert_eq!(mode & 0o777, 0o700, "{mode:o}");
}

/// A parent of `--work` whose links loop cannot be resolved and is refused.
#[test]
fn a_parent_whose_links_loop_is_refused() {
    let repository = Repository::new();
    let looped = repository.scratch.join("loop");
    symlink("loop", &looped).expect("linked");
    let call = repository.call(&["--work", &shown(&looped.join("w"))]);
    assert_eq!(
        repository.refused(&call),
        format!(
            "rejected: the work directory's parent cannot be resolved: symlink loop from {}",
            shown(&looped)
        )
    );
}

/// A run hands on each record as `plant.json` orders its members, the `files` list as written and the
/// patch's bytes, and an environment of the first variable of each name with `GIT_NO_REPLACE_OBJECTS=1`
/// in place of the caller's.
#[test]
fn a_run_hands_on_the_record_and_environment_as_given() {
    let repository = Repository::new();
    let both = format!("{}{}", patch("src/lib.rs"), patch("src/util.rs"));
    let mut members = super::repository::members("alpha", "src/lib.rs");
    members.reverse();
    for (name, value) in &mut members {
        match name.as_str() {
            "files" => *value = "[\"src/util.rs\", \"src/lib.rs\"]".to_owned(),
            "fix" => *value = "{\"commit\": \"0123abc\"}".to_owned(),
            _ => {}
        }
    }
    repository.write(
        "verification/plants/alpha/plant.json",
        super::repository::record(&members),
    );
    repository.write("verification/plants/alpha/plant.patch", &both);
    repository.commit();
    let mut call = repository.call(&["--plant", "alpha"]);
    call.env.insert(
        0,
        (
            OsString::from("GIT_NO_REPLACE_OBJECTS"),
            OsString::from("0"),
        ),
    );
    call.env
        .push((OsString::from("PATH"), OsString::from("/nonexistent")));
    let Outcome::Run(inputs) = repository.prepare(&call) else {
        panic!("the reordered record runs");
    };
    let [alpha] = inputs.plants() else {
        panic!("one plant is selected");
    };
    let order: Vec<String> = alpha
        .record()
        .iter()
        .map(|(name, _)| name.to_string())
        .collect();
    let written: Vec<String> = members.iter().map(|(name, _)| name.clone()).collect();
    assert_eq!(order, written);
    let fix: Vec<&(Text, kestrike_tools::json::Value)> = alpha.fix().iter().collect();
    assert_eq!(
        fix,
        [&(
            Text::from("commit"),
            kestrike_tools::json::Value::String(Text::from("0123abc"))
        )]
    );
    assert_eq!(
        alpha.files(),
        [&Text::from("src/util.rs"), &Text::from("src/lib.rs")]
    );
    assert_eq!(alpha.patch(), both.as_bytes());
    let mut expected = repository.env();
    expected.push((
        OsString::from("GIT_NO_REPLACE_OBJECTS"),
        OsString::from("1"),
    ));
    assert_eq!(inputs.given(), &expected);
    let above = fs::canonicalize(&repository.top).expect("the checkout resolves");
    let mut bounded = above
        .parent()
        .expect("the checkout has a parent")
        .as_os_str()
        .to_owned();
    if let Some(held) = kestrike_tools::environ::get(&expected, "GIT_CEILING_DIRECTORIES") {
        bounded.push(":");
        bounded.push(held);
    }
    kestrike_tools::environ::set(&mut expected, "GIT_CEILING_DIRECTORIES", bounded);
    assert_eq!(inputs.env(), &expected);
}

fn read_beside_the_directory_named_without_the_last_byte(name: &str) {
    let repository = Repository::new();
    let spaced = repository.scratch.join(name);
    fs::rename(&repository.top, &spaced).expect("renamed");
    let env = repository.env();
    let head = git_in(&spaced, &env, &["rev-parse", "HEAD"]);
    let head = head.trim();
    git_in(
        &repository.scratch,
        &env,
        &["clone", "-q", name, "checkout"],
    );
    let identity = [
        "-c",
        "user.name=case",
        "-c",
        "user.email=case@example.invalid",
    ];
    let empty = ["commit", "-q", "--allow-empty", "-m", "beside"];
    git_in(&repository.top, &env, &[&identity[..], &empty].concat());
    let beside = git_in(&repository.top, &env, &["rev-parse", "HEAD"]);
    assert_ne!(head, beside.trim(), "the two checkouts hold two heads");
    let call = repository.call(&[]).here(&spaced);
    let outcomes = [&spaced, &repository.scratch].map(|launcher| {
        prepare(
            launcher,
            &call.args,
            call.env.clone(),
            Ok(call.here.clone()),
        )
    });
    fs::remove_dir_all(&repository.top).expect("the clone is removed");
    fs::rename(&spaced, &repository.top).expect("renamed back");
    for outcome in outcomes {
        let Outcome::Run(inputs) = outcome else {
            panic!("the checkout {name:?} is read, not {outcome:?}");
        };
        assert_eq!((inputs.top(), inputs.head()), (spaced.as_path(), head));
    }
}

#[test]
fn a_checkout_whose_name_ends_in_a_space_is_read_and_no_directory_beside_it() {
    read_beside_the_directory_named_without_the_last_byte("checkout ");
}

#[test]
fn a_checkout_whose_name_ends_in_a_carriage_return_is_read_and_no_directory_beside_it() {
    read_beside_the_directory_named_without_the_last_byte("checkout\r");
}
