use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::symlink;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Command, ExitStatus, Output, Stdio};

use super::{CEILING, LEVEL, below, ceiling, strayed};
use crate::environ::Environ;
use crate::paths::tests::Scratch;

fn holding(value: &str) -> Environ {
    vec![(OsString::from(CEILING), OsString::from(value))]
}

fn printed(code: i32, stdout: &[u8]) -> Output {
    Output {
        status: ExitStatus::from_raw(code << 8),
        stdout: stdout.to_vec(),
        stderr: Vec::new(),
    }
}

#[test]
fn the_ceiling_is_the_directory_above_the_resolved_top_ahead_of_the_environment_s_entries() {
    let scratch = Scratch::new("top");
    let top = scratch.0.join("real/top");
    fs::create_dir_all(&top).expect("the top is made");
    let link = scratch.0.join("link");
    symlink(&top, &link).expect("the link is made");
    let above = scratch.0.join("real").into_os_string();
    assert_eq!(ceiling(&top, &Environ::new()), Ok(Some(above.clone())));
    assert_eq!(ceiling(&link, &holding("")), Ok(Some(above.clone())));
    let mut listed = above;
    listed.push(":/a:/b");
    assert_eq!(ceiling(&link, &holding("/a:/b")), Ok(Some(listed)));
    assert_eq!(ceiling(Path::new("/"), &holding("/a")), Ok(None));
}

#[test]
fn a_directory_above_the_top_whose_path_holds_a_colon_is_refused() {
    let scratch = Scratch::new("top");
    let above = scratch.0.join("a:b");
    let top = above.join("top");
    fs::create_dir_all(&top).expect("the top is made");
    assert_eq!(
        ceiling(&top, &Environ::new()),
        Err(format!(
            "{} holds a colon, so GIT_CEILING_DIRECTORIES cannot end Git's search at {}",
            above.display(),
            top.display()
        ))
    );
}

#[test]
fn a_top_level_other_than_the_resolved_top_is_a_mismatch_that_names_both() {
    let scratch = Scratch::new("top");
    let top = scratch.0.join("level/top");
    fs::create_dir_all(&top).expect("the top is made");
    let link = scratch.0.join("link");
    symlink(&top, &link).expect("the link is made");
    let line = |path: &Path| [path.as_os_str().as_encoded_bytes(), b"\n"].concat();
    let level = scratch.0.join("level");
    for named in [&top, &link] {
        assert_eq!(below(named, &printed(0, &line(&top))), None);
        assert_eq!(below(named, &printed(128, &line(&level))), None);
        assert_eq!(
            below(named, &printed(0, &line(&level))),
            Some(format!(
                "{} is not the top level of its repository, {}",
                named.display(),
                level.display()
            ))
        );
    }
    for (stdout, shown) in [(&b"top\n"[..], "top"), (b"", "")] {
        assert_eq!(
            below(&top, &printed(0, stdout)),
            Some(format!(
                "{} is not the top level of its repository, {shown}",
                top.display()
            )),
            "{shown:?}"
        );
    }
}

fn under(ceiling: Option<OsString>, at: &Path, args: &[&str]) -> ExitStatus {
    let mut git = Command::new("/usr/bin/git");
    git.arg("-C")
        .arg(at)
        .args(args)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(ceiling) = ceiling {
        git.env(CEILING, ceiling);
    }
    git.status().expect("git starts")
}

#[test]
fn git_under_the_ceiling_reads_the_repository_at_the_top_and_none_above_it() {
    let scratch = Scratch::new("top");
    let top = scratch.0.join("top");
    let below = top.join("below");
    fs::create_dir_all(&below).expect("the directories are made");
    let own = Environ::new();
    let done = |at: &Path, args: &[&str]| {
        let ceiling = Some(scratch.0.clone().into_os_string());
        assert!(under(ceiling, at, args).success(), "git {args:?}");
    };
    done(&top, &["init", "--quiet", "--template="]);
    let commit = [
        "-c",
        "user.name=case",
        "-c",
        "user.email=case@example.invalid",
    ];
    let empty = ["commit", "--quiet", "--allow-empty", "-m", "one"];
    done(
        &top,
        &[&commit[..], &["-c", "commit.gpgsign=false"], &empty].concat(),
    );
    let linked = scratch.0.join("linked");
    let path = linked.to_str().expect("a UTF-8 scratch path");
    done(&top, &["worktree", "add", "--quiet", path]);
    let ceiling = |top: &Path| ceiling(top, &own).expect("the ceiling is made");
    let read = ["--work-tree=.", "status", "--porcelain"];
    assert!(under(ceiling(&top), &top, &read).success());
    assert!(
        under(ceiling(&top), &below, &read).success(),
        "a start below the top finds the top's repository"
    );
    assert!(
        under(ceiling(&linked), &linked, &read).success(),
        "a linked worktree's top holds its own entry"
    );
    assert_eq!(under(ceiling(&below), &below, &read).code(), Some(128));
    assert!(
        under(None, &below, &LEVEL).success(),
        "a search with no ceiling finds the repository above the directory"
    );
}

fn launched_from(top: &Path, here: &Path, environ: &Environ) -> Result<(), String> {
    super::launched_from(top, here, environ).map_err(|error| error.to_string())
}

fn quiet(ceiling: &Path, path: &str) -> Environ {
    let held = [
        ("PATH", path.into()),
        ("LC_ALL", "C".into()),
        ("GIT_CONFIG_NOSYSTEM", "1".into()),
        ("GIT_CONFIG_GLOBAL", "/dev/null".into()),
        (CEILING, ceiling.as_os_str().to_owned()),
    ];
    held.map(|(name, value)| (OsString::from(name), value))
        .to_vec()
}

fn committed(scratch: &Path, top: &Path) {
    fs::create_dir_all(top.join("docs")).expect("the top is made");
    let done = |args: &[&str]| {
        let ceiling = Some(scratch.as_os_str().to_owned());
        assert!(under(ceiling, top, args).success(), "git {args:?}");
    };
    done(&["init", "--quiet", "--template="]);
    let identity = [
        "-c",
        "user.name=case",
        "-c",
        "user.email=case@example.invalid",
        "-c",
        "commit.gpgsign=false",
    ];
    let empty = ["commit", "--quiet", "--allow-empty", "-m", "one"];
    done(&[&identity[..], &empty].concat());
}

#[test]
fn a_start_at_or_below_the_top_of_its_own_repository_passes() {
    let scratch = Scratch::new("top");
    let root = scratch.0.canonicalize().expect("the scratch resolves");
    let top = root.join("top");
    committed(&root, &top);
    let linked = root.join("linked");
    let path = linked.to_str().expect("a UTF-8 scratch path");
    let added = ["worktree", "add", "--quiet", path];
    assert!(under(Some(root.clone().into_os_string()), &top, &added).success());
    let link = root.join("link");
    symlink(&top, &link).expect("the link is made");
    let nested = top.join("docs/nested");
    committed(&root, &nested);
    let environ = quiet(&root, "/usr/bin:/bin");
    for (top, here) in [
        (&top, top.clone()),
        (&top, top.join("docs")),
        (&linked, linked.clone()),
        (&link, link.clone()),
        (&link, top.join("docs")),
        (&top, link.join("docs")),
        (&top, nested.clone()),
    ] {
        assert_eq!(
            launched_from(top, &here, &environ),
            Ok(()),
            "{} from {}",
            top.display(),
            here.display()
        );
    }
    let mut redirected = environ.clone();
    redirected.push((
        OsString::from("GIT_WORK_TREE"),
        root.clone().into_os_string(),
    ));
    assert_eq!(launched_from(&top, &top.join("docs"), &redirected), Ok(()));
    let named = ["config", "core.worktree", path];
    assert!(under(Some(root.clone().into_os_string()), &top, &named).success());
    assert_eq!(launched_from(&top, &top.join("docs"), &environ), Ok(()));
    let plain = root.join("plain");
    fs::create_dir_all(&plain).expect("the directory is made");
    let mut pointed = environ.clone();
    pointed.push((
        OsString::from("GIT_DIR"),
        nested.join(".git").into_os_string(),
    ));
    assert_eq!(launched_from(&plain, &plain, &pointed), Ok(()));
}

#[test]
fn a_top_below_a_directory_with_a_colon_is_held_to_the_top_level_git_names() {
    let scratch = Scratch::new("top");
    let root = scratch.0.canonicalize().expect("the scratch resolves");
    let top = root.join("a:b/top");
    committed(&root, &top);
    let copy = top.join("copy");
    fs::create_dir_all(&copy).expect("the copy is made");
    let environ = quiet(&root, "/usr/bin:/bin");
    assert_eq!(launched_from(&top, &top.join("docs"), &environ), Ok(()));
    assert_eq!(
        launched_from(&copy, &copy, &environ),
        Err(format!(
            "{} is not the top level of its repository, {}",
            copy.display(),
            top.display()
        ))
    );
}

#[test]
fn a_top_with_no_git_entry_below_another_repository_is_refused_from_it_and_from_below_it() {
    let scratch = Scratch::new("top");
    let root = scratch.0.canonicalize().expect("the scratch resolves");
    let level = root.join("level");
    committed(&root, &level);
    let copy = level.join("copy");
    fs::create_dir_all(copy.join("docs")).expect("the copy is made");
    let environ = quiet(&root, "/usr/bin:/bin");
    for here in [copy.clone(), copy.join("docs")] {
        assert_eq!(
            launched_from(&copy, &here, &environ),
            Err(format!(
                "{} is not the top level of its repository, {}",
                copy.display(),
                level.display()
            )),
            "{}",
            here.display()
        );
    }
}

#[test]
fn a_start_outside_the_top_passes_and_starts_no_git() {
    let scratch = Scratch::new("top");
    let root = scratch.0.canonicalize().expect("the scratch resolves");
    let (top, beside, empty) = (root.join("top"), root.join("top-two"), root.join("empty"));
    for made in [&top, &beside, &empty] {
        fs::create_dir_all(made).expect("the directory is made");
    }
    let gitless = quiet(&root, empty.to_str().expect("a UTF-8 scratch path"));
    for here in [&root, &beside, Path::new("/")] {
        assert_eq!(launched_from(&top, here, &gitless), Ok(()), "{here:?}");
    }
    let started = launched_from(&top, &top, &gitless).expect_err("Git does not start");
    assert!(started.starts_with("git: "), "{started}");
}

#[test]
fn a_top_level_read_that_fails_at_or_below_the_top_is_a_refusal_in_git_s_words() {
    let scratch = Scratch::new("top");
    let root = scratch.0.canonicalize().expect("the scratch resolves");
    let (plain, bare) = (root.join("plain"), root.join("bare"));
    fs::create_dir_all(plain.join("docs")).expect("the directory is made");
    fs::create_dir_all(&bare).expect("the directory is made");
    let made = ["init", "--quiet", "--bare", "--template="];
    assert!(under(Some(root.clone().into_os_string()), &bare, &made).success());
    let stored = bare.join("copy");
    fs::create_dir_all(stored.join("docs")).expect("the copy is made");
    let environ = quiet(&root, "/usr/bin:/bin");
    for (top, words) in [
        (plain, "fatal: not a git repository"),
        (stored, "fatal: this operation must be run in a work tree"),
    ] {
        for here in [top.clone(), top.join("docs")] {
            let refused = launched_from(&top, &here, &environ).expect_err("the read fails");
            let lead = format!(
                "git -C {} rev-parse --show-toplevel: {words}",
                top.display()
            );
            assert!(refused.starts_with(&lead), "{refused}");
        }
    }
}

#[test]
fn a_top_level_at_or_below_the_top_passes_and_one_above_it_is_named_from_inside_the_top_alone() {
    let scratch = Scratch::new("top");
    let root = scratch.0.canonicalize().expect("the scratch resolves");
    let top = root.join("level/top");
    fs::create_dir_all(top.join("docs/nested")).expect("the directories are made");
    let link = root.join("link");
    symlink(&top, &link).expect("the link is made");
    let line = |path: &Path| [path.as_os_str().as_encoded_bytes(), b"\n"].concat();
    let (level, docs, nested) = (
        root.join("level"),
        top.join("docs"),
        top.join("docs/nested"),
    );
    let above = Some(format!(
        "{} is not the top level of its repository, {}",
        top.display(),
        level.display()
    ));
    for here in [&top, &docs, &nested] {
        assert_eq!(strayed(&top, here, &line(&top)), None);
        assert_eq!(strayed(&top, here, &line(&link)), None);
        assert_eq!(strayed(&top, here, &line(&nested)), None);
        assert_eq!(strayed(&top, here, &line(&level)), above);
    }
    for here in [&level, &root] {
        assert_eq!(strayed(&top, here, &line(&level)), None, "{here:?}");
    }
    assert_eq!(
        strayed(&top, &top, b"top\n"),
        Some(format!(
            "{} is not the top level of its repository, top",
            top.display()
        ))
    );
}

#[test]
fn a_top_that_is_a_link_to_itself_does_not_resolve_and_is_refused() {
    let scratch = Scratch::new("top");
    let looped = scratch.0.join("looped");
    symlink("looped", &looped).expect("the link is made");
    let unresolved = ceiling(&looped, &Environ::new()).expect_err("the link loops");
    let lead = format!("{} cannot be resolved: ", looped.display());
    assert!(unresolved.starts_with(&lead), "{unresolved}");
}
