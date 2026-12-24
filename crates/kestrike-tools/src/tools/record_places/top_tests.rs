use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::{CEILING, Launch, ceiling};
use crate::environ::{Environ, get};
use crate::fixtures::tests::script;
use crate::paths::tests::Scratch;
use crate::tools::no_python::unlaunched_within;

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

fn git(environ: &Environ, at: &Path, args: &[&str]) -> Option<Vec<u8>> {
    let ran = Command::new("/usr/bin/git")
        .arg("-C")
        .arg(at)
        .args(args)
        .env_clear()
        .envs(environ.iter().cloned())
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .expect("git starts");
    ran.status.success().then_some(ran.stdout)
}

fn committed(environ: &Environ, top: &Path) {
    fs::create_dir_all(top.join("docs")).expect("the top is made");
    let done = |args: &[&str]| assert!(git(environ, top, args).is_some(), "git {args:?}");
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

fn level(given: &Environ, here: &Path) -> Option<Vec<u8>> {
    git(given, here, &["rev-parse", "--show-toplevel"])
}

fn refused(launch: &Launch, here: &Path) -> Option<String> {
    launch.refused(|given| level(given, here))
}

fn unread(launch: &Launch) -> Option<String> {
    launch.refused(|_| panic!("a start with no refusal to name reads no top level"))
}

fn sentence(top: &Path, level: &Path) -> Option<String> {
    Some(format!(
        "{} is not the top level of its repository, {}",
        top.display(),
        level.display()
    ))
}

fn rooted(scratch: &Scratch) -> PathBuf {
    scratch.0.canonicalize().expect("the scratch resolves")
}

#[test]
fn a_start_in_the_top_s_own_repository_reads_no_top_level_and_takes_the_ceiling_above_the_top() {
    let scratch = Scratch::new("launch");
    let root = rooted(&scratch);
    let environ = quiet(&root, "/usr/bin:/bin");
    let top = root.join("top");
    committed(&environ, &top);
    let linked = root.join("linked");
    let path = linked.to_str().expect("a UTF-8 scratch path");
    assert!(git(&environ, &top, &["worktree", "add", "--quiet", path]).is_some());
    let link = root.join("link");
    symlink(&top, &link).expect("the link is made");
    let nested = top.join("docs/nested");
    committed(&environ, &nested);
    let mut bounded = root.clone().into_os_string();
    bounded.push(":");
    bounded.push(&root);
    for (top, here) in [
        (&top, top.clone()),
        (&top, top.join("docs")),
        (&top, top.join(".git")),
        (&linked, linked.clone()),
        (&link, link.join("docs")),
        (&link, top.join("docs")),
        (&top, link.join("docs")),
        (&top, nested.clone()),
    ] {
        let launch = Launch::at(top, &here, environ.clone()).expect("the paths resolve");
        let place = format!("{} from {}", top.display(), here.display());
        assert_eq!(unread(&launch), None, "{place}");
        assert_eq!(get(launch.environ(), CEILING), Some(&bounded), "{place}");
        assert_eq!(launch.given(), &environ, "{place}");
    }
}

#[test]
fn a_start_outside_the_top_keeps_its_environment_and_reads_no_top_level() {
    let scratch = Scratch::new("launch");
    let root = rooted(&scratch);
    let environ = quiet(&root, "/usr/bin:/bin");
    let (top, beside) = (root.join("top"), root.join("top-two"));
    for made in [&top, &beside] {
        fs::create_dir_all(made).expect("the directory is made");
    }
    for here in [&root, &beside, Path::new("/")] {
        let launch = Launch::at(&top, here, environ.clone()).expect("the paths resolve");
        assert_eq!(unread(&launch), None, "{here:?}");
        assert_eq!(launch.environ(), &environ, "{here:?}");
        assert_eq!(launch.strayed(&beside), None, "{here:?}");
    }
}

#[test]
fn a_top_with_no_git_entry_below_another_repository_is_refused_by_either_spelling() {
    let scratch = Scratch::new("launch");
    let root = rooted(&scratch);
    let environ = quiet(&root, "/usr/bin:/bin");
    let outer = root.join("outer");
    committed(&environ, &outer);
    let copy = outer.join("copy");
    fs::create_dir_all(copy.join("docs")).expect("the copy is made");
    let link = root.join("link");
    symlink(&copy, &link).expect("the link is made");
    for (top, here) in [
        (&copy, copy.clone()),
        (&copy, copy.join("docs")),
        (&link, copy.join("docs")),
        (&copy, link.join("docs")),
    ] {
        let launch = Launch::at(top, &here, environ.clone()).expect("the paths resolve");
        let place = format!("{} from {}", top.display(), here.display());
        assert_eq!(refused(&launch, &here), sentence(top, &outer), "{place}");
        let found = git(launch.environ(), &here, &["rev-parse", "--git-dir"]);
        assert_eq!(
            found, None,
            "{place}: Git finds no repository below the ceiling"
        );
    }
}

#[test]
fn a_repository_of_its_own_below_a_top_with_no_git_entry_is_read_and_none_above_it() {
    let scratch = Scratch::new("launch");
    let root = rooted(&scratch);
    let environ = quiet(&root, "/usr/bin:/bin");
    let outer = root.join("outer");
    committed(&environ, &outer);
    let copy = outer.join("copy");
    let nested = copy.join("nested");
    committed(&environ, &nested);
    let launch = Launch::at(&copy, &nested, environ.clone()).expect("the paths resolve");
    assert_eq!(unread(&launch), None);
    let read = |environ: &Environ| level(environ, &nested).map(PathBuf::from_vec_lossy);
    assert_eq!(read(launch.environ()), Some(nested.clone()));
    fs::rename(nested.join(".git"), root.join("away")).expect("the entry is moved");
    assert_eq!(
        read(&environ),
        Some(outer),
        "the caller's search reaches the repository above"
    );
    assert_eq!(read(launch.environ()), None, "the search ends at the top");
}

trait Lossy {
    fn from_vec_lossy(bytes: Vec<u8>) -> PathBuf;
}

impl Lossy for PathBuf {
    fn from_vec_lossy(bytes: Vec<u8>) -> PathBuf {
        PathBuf::from(String::from_utf8_lossy(&bytes).trim_end_matches('\n'))
    }
}

#[test]
fn a_copy_that_the_repository_above_names_as_its_work_tree_finds_no_repository() {
    let scratch = Scratch::new("launch");
    let root = rooted(&scratch);
    let environ = quiet(&root, "/usr/bin:/bin");
    for (above, colon) in [("plain", false), ("a:b", true)] {
        let outer = root.join(above).join("outer");
        committed(&environ, &outer);
        let copy = outer.join("copy");
        fs::create_dir_all(copy.join("docs")).expect("the copy is made");
        let path = copy.to_str().expect("a UTF-8 scratch path");
        let mut named = environ.clone();
        named.push((
            OsString::from("GIT_WORK_TREE"),
            copy.clone().into_os_string(),
        ));
        for (given, set) in [(&named, false), (&environ, true)] {
            if set {
                assert!(git(&environ, &outer, &["config", "core.worktree", path]).is_some());
            }
            for here in [copy.clone(), copy.join("docs")] {
                let place = format!("{above}, core.worktree {set}, from {}", here.display());
                let printed = level(given, &here).map(PathBuf::from_vec_lossy);
                assert_eq!(printed, Some(copy.clone()), "{place}: Git prints the copy");
                let launch = Launch::at(&copy, &here, given.clone()).expect("the paths resolve");
                let named_above = refused(&launch, &here);
                let found = git(launch.environ(), &here, &["rev-parse", "--git-dir"]);
                if colon {
                    unbounded(named_above, &outer, &here, &place);
                } else {
                    assert_eq!(named_above, None, "{place}");
                    assert_eq!(
                        found, None,
                        "{place}: Git finds no repository below the ceiling"
                    );
                }
            }
        }
    }
}

fn unbounded(refusal: Option<String>, above: &Path, here: &Path, place: &str) {
    let words = refusal.expect("the start is refused");
    let lead = format!("{} holds a colon, so ", above.display());
    let end = format!(
        ", and no directory from {} up to it holds a .git entry",
        here.display()
    );
    assert!(
        words.starts_with(&lead) && words.ends_with(&end),
        "{place}: {words}"
    );
}

#[test]
fn a_copy_in_a_bare_repository_finds_no_repository_and_is_refused_where_no_ceiling_stands() {
    let scratch = Scratch::new("launch");
    let root = rooted(&scratch);
    let environ = quiet(&root, "/usr/bin:/bin");
    for (above, colon) in [("plain", false), ("a:b", true)] {
        let bare = root.join(above).join("bare");
        fs::create_dir_all(&bare).expect("the directory is made");
        let made = ["init", "--quiet", "--bare", "--template="];
        assert!(git(&environ, &bare, &made).is_some());
        let copy = bare.join("copy");
        fs::create_dir_all(copy.join("docs")).expect("the copy is made");
        for here in [copy.clone(), copy.join("docs")] {
            let place = format!("{above}, from {}", here.display());
            assert_eq!(level(&environ, &here), None, "{place}: no top level");
            let reached = git(&environ, &here, &["rev-parse", "--git-dir"]);
            assert_eq!(
                reached.map(PathBuf::from_vec_lossy),
                Some(bare.clone()),
                "{place}: the caller's search reaches the bare repository"
            );
            let launch = Launch::at(&copy, &here, environ.clone()).expect("the paths resolve");
            let named_above = refused(&launch, &here);
            let found = git(launch.environ(), &here, &["rev-parse", "--git-dir"]);
            if colon {
                unbounded(named_above, &bare, &here, &place);
            } else {
                assert_eq!(named_above, None, "{place}");
                assert_eq!(
                    found, None,
                    "{place}: Git finds no repository below the ceiling"
                );
            }
        }
    }
}

#[test]
fn a_repository_below_a_directory_with_a_colon_reads_as_given_and_a_copy_in_it_is_refused() {
    let scratch = Scratch::new("launch");
    let root = rooted(&scratch);
    let environ = quiet(&root, "/usr/bin:/bin");
    let top = root.join("a:b/top");
    committed(&environ, &top);
    let launch = Launch::at(&top, &top.join("docs"), environ.clone()).expect("the paths resolve");
    assert_eq!(unread(&launch), None);
    assert_eq!(launch.environ(), &environ);
    let copy = top.join("copy");
    fs::create_dir_all(&copy).expect("the copy is made");
    let launch = Launch::at(&copy, &copy, environ.clone()).expect("the paths resolve");
    assert_eq!(refused(&launch, &copy), sentence(&copy, &top));
}

#[test]
fn a_start_with_no_repository_above_it_or_with_git_dir_set_names_no_refusal() {
    let scratch = Scratch::new("launch");
    let root = rooted(&scratch);
    let environ = quiet(&root, "/usr/bin:/bin");
    let plain = root.join("plain");
    fs::create_dir_all(plain.join("docs")).expect("the directory is made");
    for here in [plain.clone(), plain.join("docs")] {
        let launch = Launch::at(&plain, &here, environ.clone()).expect("the paths resolve");
        assert_eq!(level(&environ, &here), None, "Git finds no repository");
        assert_eq!(refused(&launch, &here), None, "{}", here.display());
    }
    let mut pointed = environ.clone();
    pointed.push((OsString::from("GIT_DIR"), OsString::from("../.git")));
    let launch = Launch::at(&plain, &plain.join("docs"), pointed).expect("the paths resolve");
    assert_eq!(unread(&launch), None);
}

#[test]
fn a_top_or_a_working_directory_that_does_not_resolve_is_an_error_that_names_it() {
    let scratch = Scratch::new("launch");
    let root = rooted(&scratch);
    let looped = root.join("looped");
    symlink("looped", &looped).expect("the link is made");
    let unresolved = ceiling(&looped, &Environ::new()).expect_err("the link loops");
    let lead = format!("{} cannot be resolved: ", looped.display());
    assert!(unresolved.starts_with(&lead), "{unresolved}");
    for (top, here) in [(&looped, &root), (&root, &looped)] {
        let Err(words) = Launch::at(top, here, Environ::new()) else {
            panic!("{} from {} resolves", top.display(), here.display());
        };
        assert!(words.starts_with(&lead), "{words}");
    }
}

#[test]
fn a_top_level_outside_the_top_is_named_from_inside_the_top_alone() {
    let scratch = Scratch::new("launch");
    let root = rooted(&scratch);
    let top = root.join("level/top");
    fs::create_dir_all(top.join("docs/nested")).expect("the directories are made");
    let link = root.join("link");
    symlink(&top, &link).expect("the link is made");
    let (above, nested) = (root.join("level"), top.join("docs/nested"));
    for (named, here) in [
        (&top, top.clone()),
        (&top, top.join("docs")),
        (&link, nested.clone()),
        (&top, link.join("docs")),
    ] {
        let launch = Launch::at(named, &here, Environ::new()).expect("the paths resolve");
        let place = format!("{} from {}", named.display(), here.display());
        for inside in [&top, &link, &nested] {
            assert_eq!(launch.strayed(inside), None, "{place}");
        }
        assert_eq!(launch.strayed(&above), sentence(named, &above), "{place}");
        let relative = Path::new("top");
        assert_eq!(
            launch.strayed(relative),
            sentence(named, relative),
            "{place}"
        );
    }
}

#[test]
fn the_read_that_names_the_repository_above_is_stopped_at_its_limit() {
    let scratch = Scratch::new("launch");
    let root = rooted(&scratch);
    let environ = quiet(&root, "/usr/bin:/bin");
    let outer = root.join("outer");
    committed(&environ, &outer);
    let copy = outer.join("copy");
    fs::create_dir_all(&copy).expect("the copy is made");
    let stand = root.join("stand");
    fs::create_dir_all(&stand).expect("the directory is made");
    let started = root.join("started");
    let body = format!(
        "#!/bin/sh\necho $$ > '{}'\nexec /usr/bin/sleep 600\n",
        started.display()
    );
    script(&stand.join("git"), &body);
    let stalled = quiet(&root, stand.to_str().expect("a UTF-8 scratch path"));
    let launch = Launch::at(&copy, &copy, stalled).expect("the paths resolve");
    let began = Instant::now();
    let named_above = unlaunched_within(&launch, Duration::from_millis(300));
    let taken = began.elapsed();
    assert_eq!(
        named_above, None,
        "a read that gives no answer names no repository"
    );
    assert!(taken < Duration::from_secs(30), "{taken:?}");
    let pid = fs::read_to_string(&started).expect("the stand-in started");
    let stat = fs::read_to_string(format!("/proc/{}/stat", pid.trim()));
    let gone = stat.map_or(true, |stat| stat.contains(") Z "));
    assert!(gone, "the stand-in is killed");
}
