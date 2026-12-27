use std::ffi::OsString;
use std::fs;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Output, Stdio};
use std::time::{Duration, Instant};

use super::surface::{check_names, ended, exited, inexact, listed};
use super::{COMPILED, GIT_SECONDS, MANIFESTS, PACKAGES, build_sources, compiled_sources};
use crate::environ::Environ;
use crate::fixtures::tests::script;
use crate::genmc::refusal::{Code, Error};
use crate::paths::tests::Scratch;
use crate::process::Interrupt;

/// The returned `PATH` confines command lookup to the case's stand-in directory.
fn stand_in(scratch: &Scratch, body: &str) -> Environ {
    let directory = scratch.0.join("bin");
    fs::create_dir(&directory).expect("the directory is made");
    script(&directory.join("git"), &format!("#!/bin/sh\n{body}\n"));
    vec![(OsString::from("PATH"), directory.into_os_string())]
}

fn refused<T: std::fmt::Debug>(result: Result<T, Error>) -> (Code, String) {
    match result {
        Err(Error::Refusal(refusal)) => (refusal.code(), refusal.reason().to_owned()),
        other => panic!("{other:?} is no refusal"),
    }
}

#[test]
fn the_bound_on_the_listing_is_sixty_seconds() {
    assert_eq!(GIT_SECONDS, 60);
}

/// The paths `a/b` and `a-b/c` tell an order by components from an order by bytes.
#[test]
fn the_listing_starts_git_on_the_two_packages_and_sorts_what_it_lists() {
    let scratch = Scratch::new("surface");
    let environ = stand_in(
        &scratch,
        r#"printf '%s\n' "$@" > "${0%/*}/../argv"
printf 'crates/spdk-sys/a-b/c\0crates/kestrike/src/z.rs\0crates/spdk-sys/a/b\0crates/kestrike/Cargo.toml\0'"#,
    );
    let top = scratch.0.join("top");
    let extra = ["crates/more", "tool.sh"];
    let sources = compiled_sources(&top, &environ, &extra).expect("the stand-in lists");
    let mut wanted: Vec<PathBuf> = MANIFESTS.iter().map(PathBuf::from).collect();
    wanted.extend(
        [
            "crates/kestrike/Cargo.toml",
            "crates/kestrike/src/z.rs",
            "crates/spdk-sys/a/b",
            "crates/spdk-sys/a-b/c",
        ]
        .map(PathBuf::from),
    );
    assert_eq!(sources, wanted);
    let argv = fs::read_to_string(scratch.0.join("argv")).expect("the stand-in wrote its argv");
    let top = top.to_str().expect("a UTF-8 scratch path");
    let roots: Vec<String> = COMPILED
        .iter()
        .chain(&extra)
        .map(|root| format!("{top}/{root}\n"))
        .collect();
    assert_eq!(
        argv,
        format!(
            "-C\n{top}\n--work-tree=.\nls-files\n-z\n--\n{}",
            roots.concat()
        )
    );
}

#[test]
fn a_relative_top_names_one_directory_for_the_start_and_the_packages() {
    let scratch = Scratch::new("surface");
    let environ = stand_in(
        &scratch,
        r#"printf '%s\n' "$@" > "${0%/*}/../argv"
printf 'crates/kestrike/src/lib.rs\0'"#,
    );
    let sources =
        compiled_sources(Path::new("rel/top"), &environ, &[]).expect("the stand-in lists");
    let listed: Vec<PathBuf> = MANIFESTS
        .iter()
        .chain(&["crates/kestrike/src/lib.rs"])
        .map(PathBuf::from)
        .collect();
    assert_eq!(sources, listed);
    let argv = fs::read_to_string(scratch.0.join("argv")).expect("the stand-in wrote its argv");
    let top = std::env::current_dir()
        .expect("the working directory is read")
        .join("rel/top");
    let top = top.to_str().expect("a UTF-8 working directory");
    let roots = COMPILED.map(|root| format!("{top}/{root}"));
    assert_eq!(
        argv,
        format!(
            "-C\n{top}\n--work-tree=.\nls-files\n-z\n--\n{}\n{}\n",
            roots[0], roots[1]
        )
    );
}

#[test]
fn a_relative_top_lists_what_its_absolute_spelling_lists() {
    let scratch = Scratch::new("surface");
    let top = scratch.0.join("top");
    for package in COMPILED {
        fs::create_dir_all(top.join(package).join("src")).expect("the package is made");
        fs::write(top.join(package).join("src/lib.rs"), "\n").expect("the source is written");
    }
    let environ: Environ = vec![(OsString::from("PATH"), OsString::from("/usr/bin:/bin"))];
    let git = |args: &[&str]| {
        let status = Command::new("/usr/bin/git")
            .arg("-C")
            .arg(&top)
            .args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("GIT_CEILING_DIRECTORIES", &scratch.0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("git starts");
        assert!(status.success(), "git {args:?}");
    };
    git(&["init", "-q"]);
    git(&["add", "--", "crates"]);
    let here = std::env::current_dir().expect("the working directory is read");
    let mut relative = PathBuf::new();
    for _ in here.components().skip(1) {
        relative.push("..");
    }
    relative.push(top.strip_prefix("/").expect("an absolute scratch path"));
    let absolute = compiled_sources(&top, &environ, &[]).expect("the absolute top lists");
    let named = compiled_sources(&relative, &environ, &[]).expect("the relative top lists");
    assert_eq!(named, absolute);
    for package in COMPILED {
        let source = Path::new(package).join("src/lib.rs");
        assert!(named.contains(&source), "{}", source.display());
    }
}

/// A scratch repository whose top holds one committed source in each compiled package, and the
/// environment its Git children start in. The ceiling ends Git's search at the scratch directory.
struct Committed {
    top: PathBuf,
    environ: Environ,
}

impl Committed {
    fn new(scratch: &Scratch) -> Self {
        let top = scratch.0.join("top");
        sourced(&top);
        let environ: Environ = [
            ("PATH", OsString::from("/usr/bin:/bin")),
            ("HOME", scratch.0.clone().into_os_string()),
            (
                "GIT_CEILING_DIRECTORIES",
                scratch.0.clone().into_os_string(),
            ),
            ("GIT_CONFIG_NOSYSTEM", OsString::from("1")),
            ("GIT_CONFIG_GLOBAL", OsString::from("/dev/null")),
        ]
        .map(|(name, value)| (OsString::from(name), value))
        .to_vec();
        let committed = Self { top, environ };
        committed.done(&["init", "--quiet", "--template="]);
        committed.done(&["add", "--", "crates"]);
        committed.done(&["commit", "--quiet", "-m", "one"]);
        committed
    }

    fn git(&self, args: &[&str]) -> Output {
        Command::new("/usr/bin/git")
            .args([
                "-c",
                "user.name=case",
                "-c",
                "user.email=case@example.invalid",
            ])
            .args(["-c", "commit.gpgsign=false", "-C"])
            .arg(&self.top)
            .args(args)
            .env_clear()
            .envs(self.environ.iter().map(|(name, value)| (name, value)))
            .stdin(Stdio::null())
            .output()
            .expect("git starts")
    }

    fn done(&self, args: &[&str]) -> Vec<u8> {
        let output = self.git(args);
        assert!(output.status.success(), "git {args:?}: {output:?}");
        output.stdout
    }
}

fn sourced(top: &Path) {
    for package in COMPILED {
        fs::create_dir_all(top.join(package).join("src")).expect("the package is made");
        fs::write(top.join(package).join("src/lib.rs"), "one\n").expect("the source is written");
    }
}

#[test]
fn the_listing_reads_the_top_under_a_core_worktree_that_names_another_tree() {
    let scratch = Scratch::new("surface");
    let committed = Committed::new(&scratch);
    let top = &committed.top;
    let (git, done) = (
        |args: &[&str]| committed.git(args),
        |args: &[&str]| committed.done(args),
    );
    let environ = &committed.environ;
    let wanted: Vec<PathBuf> = MANIFESTS
        .iter()
        .map(PathBuf::from)
        .chain(COMPILED.map(|package| Path::new(package).join("src/lib.rs")))
        .collect();
    let package = top.join(COMPILED[0]);
    let package = package.to_str().expect("a UTF-8 scratch path");
    let plain = ["ls-files", "-z", "--", package];
    let clone = scratch.0.join("clone");
    let second = clone.to_str().expect("a UTF-8 scratch path");
    done(&["clone", "--quiet", "--template=", ".", second]);
    done(&["config", "core.worktree", second]);
    fs::write(top.join(COMPILED[0]).join("src/lib.rs"), "two\n").expect("the source changes");
    assert!(
        !git(&plain).status.success(),
        "a listing without a pinned work tree refuses the top's own path"
    );
    assert_eq!(
        compiled_sources(top, environ, &[]).expect("the top lists under a second tree"),
        wanted
    );
    let above = scratch.0.to_str().expect("a UTF-8 scratch path");
    done(&["config", "core.worktree", above]);
    assert_eq!(
        done(&plain),
        b"",
        "a listing without a pinned work tree names no entry of the top"
    );
    assert_eq!(
        compiled_sources(top, environ, &[]).expect("the top lists under a tree above it"),
        wanted
    );
}

#[test]
fn the_listing_reads_the_top_s_index_under_a_git_index_file_of_another_repository() {
    let scratch = Scratch::new("surface");
    let committed = Committed::new(&scratch);
    let other = scratch.0.join("other");
    let second = other.to_str().expect("a UTF-8 scratch path");
    committed.done(&["init", "--quiet", "--template=", second]);
    fs::write(other.join("a.txt"), "a\n").expect("the file is written");
    committed.done(&["-C", second, "add", "--", "a.txt"]);
    let mut environ = committed.environ.clone();
    crate::environ::set(
        &mut environ,
        "GIT_INDEX_FILE",
        other.join(".git/index").into(),
    );
    let foreign = Command::new("/usr/bin/git")
        .arg("-C")
        .arg(&committed.top)
        .args(["ls-files", "-z"])
        .env_clear()
        .envs(environ.iter().map(|(name, value)| (name, value)))
        .stdin(Stdio::null())
        .output()
        .expect("git starts");
    assert_eq!(foreign.stdout, b"a.txt\0", "{foreign:?}");
    let wanted: Vec<PathBuf> = MANIFESTS
        .iter()
        .map(PathBuf::from)
        .chain(COMPILED.map(|package| Path::new(package).join("src/lib.rs")))
        .collect();
    assert_eq!(
        compiled_sources(&committed.top, &environ, &[]).expect("the top's index lists"),
        wanted
    );
}

/// The packages under the top hold the paths the repository above the top tracks, so a listing
/// that read that repository's index with the work tree at the top would name them.
#[test]
fn a_top_below_its_repository_s_top_level_is_refused_with_the_top_and_the_top_level() {
    let scratch = Scratch::new("surface");
    let committed = Committed::new(&scratch);
    let below = committed.top.join("below");
    sourced(&below);
    let (code, reason) = refused(compiled_sources(&below, &committed.environ, &[]));
    assert_eq!(code, Code::ToolFailure);
    assert_eq!(
        reason,
        format!(
            "git ls-files cannot list the compiled packages: {} is not the top level of its \
             repository, {}",
            below.display(),
            committed.top.display()
        )
    );
}

#[test]
fn a_listing_that_names_no_file_is_a_tool_failure() {
    let empty = "git ls-files lists no file of the compiled packages";
    let scratch = Scratch::new("surface");
    let environ = stand_in(&scratch, "exit 0");
    let (code, reason) = refused(compiled_sources(&scratch.0, &environ, &[]));
    assert_eq!((code, reason.as_str()), (Code::ToolFailure, empty));
    let committed = Committed::new(&scratch);
    committed.done(&["rm", "--quiet", "--cached", "-r", "--", "crates"]);
    let (code, reason) = refused(compiled_sources(&committed.top, &committed.environ, &[]));
    assert_eq!((code, reason.as_str()), (Code::ToolFailure, empty));
}

fn manifested(top: &Path, reached: &[&str]) {
    let entries: String = reached
        .iter()
        .map(|package| {
            let name = package.rsplit('/').next().expect("a package has a name");
            format!("{name} = {{ path = \"../{name}\" }}\n")
        })
        .collect();
    let package = format!("[package]\nname = \"x\"\n\n[dependencies]\n{entries}");
    fs::write(top.join("Cargo.toml"), "[workspace]\n").expect("the workspace's manifest");
    for (directory, text) in std::iter::once((PACKAGES[0], package.as_str())).chain(
        reached
            .iter()
            .map(|package| (*package, "[package]\nname = \"y\"\n")),
    ) {
        fs::create_dir_all(top.join(directory)).expect("the package is made");
        fs::write(top.join(directory).join("Cargo.toml"), text).expect("the manifest");
    }
}

#[test]
fn a_listing_without_a_package_s_path_or_without_a_path_the_build_read_is_a_tool_failure() {
    let outside = "crates/kestrike-tools/src/measure/sha256.rs";
    let [package, dependency, further] = PACKAGES;
    let lacks =
        |package: &str| format!("git ls-files lists no file of the compiled package {package}");
    let unlisted = format!(
        "the build read '{outside}' below the checkout, and Git tracks no file at or below it, \
         so no receipt can bind that input"
    );
    let unreached = |package: &str| {
        format!(
            "git ls-files lists files of {package}, a package the judge reads, and no path \
             dependency reaches it from {}: the judge's list names a package the build does not \
             compile",
            PACKAGES[0]
        )
    };
    let files = [
        format!("{package}/src/lib.rs"),
        format!("{dependency}/build.rs"),
        outside.to_owned(),
        format!("{further}/src/lib.rs"),
    ];
    let beside = format!("{package}-tools/src/lib.rs");
    let two = [dependency];
    let three = [dependency, further];
    let rows: [(&[&str], Vec<&str>, Option<String>); 10] = [
        (&two, vec![outside], Some(lacks(package))),
        (&two, vec![&files[0], outside], Some(lacks(dependency))),
        (&two, vec![&files[1], outside], Some(lacks(package))),
        (
            &two,
            vec![&beside, &files[1], outside],
            Some(lacks(package)),
        ),
        (
            &two,
            vec![package, &files[1], outside],
            Some(lacks(package)),
        ),
        (&two, vec![&files[0], &files[1]], Some(unlisted)),
        (&two, vec![&files[0], &files[1], outside], None),
        (
            &two,
            vec![&files[0], &files[1], outside, &files[3]],
            Some(unreached(further)),
        ),
        (
            &three,
            vec![&files[0], &files[1], outside],
            Some(lacks(further)),
        ),
        (&three, vec![&files[0], &files[1], outside, &files[3]], None),
    ];
    for (number, (reached, listing, refusal)) in rows.into_iter().enumerate() {
        let scratch = Scratch::new("surface");
        manifested(&scratch.0, reached);
        let printed: String = listing.iter().map(|name| format!("{name}\\0")).collect();
        let environ = stand_in(&scratch, &format!("printf '{printed}'"));
        let sources = build_sources(&scratch.0, &environ, &[outside.to_owned()]);
        match refusal {
            Some(refusal) => {
                let (code, reason) = refused(sources);
                assert_eq!((code, reason), (Code::ToolFailure, refusal), "row {number}");
            }
            None => {
                let mut wanted = vec![PathBuf::from("Cargo.toml")];
                wanted.extend(
                    std::iter::once(package)
                        .chain(reached.iter().copied())
                        .map(|package| Path::new(package).join("Cargo.toml")),
                );
                let mut tracked: Vec<PathBuf> = listing.iter().map(PathBuf::from).collect();
                tracked.sort();
                wanted.extend(tracked);
                assert_eq!(sources.expect("the whole listing"), wanted, "row {number}");
            }
        }
    }
}

/// The stand-in returns `native-b/c.rs` and `taken.rs.orig` to test whether `build_sources`
/// distinguishes path-component matches from string-prefix matches.
#[test]
fn the_listing_keeps_the_packages_files_and_those_at_or_below_a_path_the_build_read() {
    let [package, dependency, further] = PACKAGES;
    let scratch = Scratch::new("surface");
    manifested(&scratch.0, &[dependency]);
    let listing = [
        "crates/other/native/a.patch".to_owned(),
        "crates/other/native-b/c.rs".to_owned(),
        "crates/other/src/taken.rs".to_owned(),
        "crates/other/src/taken.rs.orig".to_owned(),
        format!("{package}/src/lib.rs"),
        format!("{dependency}/build.rs"),
    ];
    let printed: String = listing.iter().map(|name| format!("{name}\\0")).collect();
    let environ = stand_in(
        &scratch,
        &format!("printf '%s\\n' \"$@\" > \"${{0%/*}}/../argv\"\nprintf '{printed}'"),
    );
    let read = [
        "crates/other/native".to_owned(),
        "crates/other/src/taken.rs".to_owned(),
        format!("{package}/src/lib.rs"),
    ];
    let sources = build_sources(&scratch.0, &environ, &read).expect("the listing");
    let wanted: Vec<PathBuf> = [
        "Cargo.toml",
        "crates/kestrike/Cargo.toml",
        "crates/spdk-sys/Cargo.toml",
        "crates/kestrike/src/lib.rs",
        "crates/other/native/a.patch",
        "crates/other/src/taken.rs",
        "crates/spdk-sys/build.rs",
    ]
    .map(PathBuf::from)
    .to_vec();
    assert_eq!(sources, wanted);
    let argv = fs::read_to_string(scratch.0.join("argv")).expect("the stand-in wrote its argv");
    let top = scratch.0.to_str().expect("a UTF-8 scratch path");
    let roots: String = [package, dependency, further, &read[0], &read[1]]
        .iter()
        .map(|root| format!("{top}/{root}\n"))
        .collect();
    assert_eq!(
        argv,
        format!("-C\n{top}\n--work-tree=.\nls-files\n-z\n--\n{roots}")
    );
}

#[test]
fn a_git_that_exits_other_than_zero_is_a_tool_failure() {
    let scratch = Scratch::new("surface");
    let environ = stand_in(&scratch, "echo ' fatal: not a repository ' >&2\nexit 3");
    let (code, reason) = refused(compiled_sources(&scratch.0, &environ, &[]));
    assert_eq!(code, Code::ToolFailure);
    assert_eq!(
        reason,
        "git ls-files cannot list the compiled packages: git exited 3: fatal: not a repository"
    );
}

/// The stand-in writes its process id ahead of the sleep, so the case reads which child the capture
/// had to end.
#[test]
fn a_git_past_its_bound_is_killed_and_refused() {
    let scratch = Scratch::new("surface");
    let environ = stand_in(
        &scratch,
        r#"echo $$ > "${0%/*}/../pid"
exec /usr/bin/sleep 30"#,
    );
    let started = Instant::now();
    let ended = listed(
        Path::new(&scratch.0),
        &environ,
        &[],
        Duration::from_secs(1),
        &Interrupt::new(),
    );
    assert_eq!(
        ended,
        Err("git ls-files did not end within 1 seconds".to_owned())
    );
    assert!(started.elapsed() < Duration::from_secs(10));
    if let Ok(pid) = fs::read_to_string(scratch.0.join("pid")) {
        assert!(
            !Path::new("/proc").join(pid.trim()).exists(),
            "the stand-in {pid} is reaped"
        );
    }
}

#[test]
fn a_recorded_signal_ends_the_listing_with_its_number() {
    let scratch = Scratch::new("surface");
    let environ = stand_in(&scratch, "exec /usr/bin/sleep 30");
    let interrupt = Interrupt::new();
    interrupt.record(libc::SIGTERM);
    let started = Instant::now();
    let ended = listed(
        Path::new(&scratch.0),
        &environ,
        &[],
        Duration::from_secs(30),
        &interrupt,
    );
    assert_eq!(ended, Err("signal 15 interrupted it".to_owned()));
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[test]
fn a_git_killed_by_a_signal_is_named_by_its_number() {
    let output = Output {
        status: ExitStatus::from_raw(libc::SIGKILL),
        stdout: b"crates/kestrike/src/lib.rs\0".to_vec(),
        stderr: b" killed \n".to_vec(),
    };
    assert_eq!(
        exited(output),
        Err("git died with signal 9: killed".to_owned())
    );
}

#[test]
fn a_child_the_capture_left_running_is_killed_and_reaped() {
    let child = Command::new("/usr/bin/sleep")
        .arg("30")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the sleeper starts");
    let proc = Path::new("/proc").join(child.id().to_string());
    assert!(proc.exists(), "the sleeper runs");
    assert_eq!(
        ended(child, "its capture failed".to_owned()),
        "its capture failed"
    );
    assert!(!proc.exists(), "the sleeper is reaped");
}

#[test]
fn a_git_that_cannot_start_is_a_tool_failure() {
    let scratch = Scratch::new("surface");
    let environ = vec![(OsString::from("PATH"), scratch.0.clone().into_os_string())];
    let (code, reason) = refused(compiled_sources(&scratch.0, &environ, &[]));
    assert_eq!(code, Code::ToolFailure);
    assert!(
        reason.starts_with("git ls-files cannot list the compiled packages: git cannot start: "),
        "{reason}"
    );
}

#[test]
fn a_listing_that_is_no_utf8_is_a_tool_failure() {
    let scratch = Scratch::new("surface");
    let environ = stand_in(&scratch, r"printf 'crates/kestrike/\377.rs\0'");
    let (code, reason) = refused(compiled_sources(&scratch.0, &environ, &[]));
    assert_eq!(code, Code::ToolFailure);
    assert!(
        reason.starts_with("git ls-files lists a compiled path that is not UTF-8: "),
        "{reason}"
    );
}

#[test]
fn a_name_is_inexact_for_other_white_space_a_space_at_its_end_and_a_step_that_ends_in_a_backslash()
{
    let rows = [
        ("crates/kestrike/src/lib.rs", false),
        ("a b/c d.rs", false),
        ("mid\\dle.rs", false),
        ("a\\ b.rs", false),
        ("zero\u{200b}width.rs", false),
        ("dir /inner.rs", false),
        ("limit.rs ", true),
        ("limit.rs\t", true),
        ("a\tb.rs", true),
        ("a\nb.rs", true),
        ("a\u{b}b.rs", true),
        ("a\u{c}b.rs", true),
        ("a.rs\r", true),
        ("a.rs\u{85}", true),
        ("a.rs\u{a0}", true),
        ("em\u{2003}mid.rs", true),
        ("a.rs\u{3000}", true),
        ("end\\", true),
        ("dir\\/inner.rs", true),
    ];
    for (name, flagged) in rows {
        assert_eq!(inexact(name), flagged, "{name:?}");
    }
}

#[test]
fn a_tracked_name_that_is_inexact_fails_the_check_of_the_checkout_s_names() {
    let unstated = "a name that Cargo's dependency record cannot state: it holds white space \
                    other than a space, ends in a space, or has a step that ends in a backslash";
    let rows = [
        (
            r"Cargo.toml\0docs/a b.md\0crates/kestrike/src/mid\\dle.rs\0",
            None,
        ),
        (
            r"Cargo.toml\0crates/kestrike-tools/src/measure/sha256.rs\t\0",
            Some(r"'crates/kestrike-tools/src/measure/sha256.rs\t'"),
        ),
        (
            r"Cargo.toml\0scripts/dir\\/tool.sh\0",
            Some(r"'scripts/dir\\/tool.sh'"),
        ),
    ];
    for (names, shown) in rows {
        let scratch = Scratch::new("surface");
        let environ = stand_in(
            &scratch,
            &format!("printf '%s\\n' \"$@\" > \"${{0%/*}}/../argv\"\nprintf '{names}'"),
        );
        let top = scratch.0.join("top");
        let checked = check_names(&top, &environ);
        match shown {
            None => assert!(checked.is_ok(), "{names:?}: {checked:?}"),
            Some(shown) => assert_eq!(
                refused(checked),
                (Code::ToolFailure, format!("Git tracks {shown}, {unstated}")),
                "{names:?}"
            ),
        }
        let argv = fs::read_to_string(scratch.0.join("argv")).expect("the stand-in wrote argv");
        let top = top.to_str().expect("a UTF-8 scratch path");
        let whole = format!("\n--\n{top}/crates/kestrike\n{top}/crates/spdk-sys\n{top}/\n");
        assert!(
            argv.ends_with(&whole),
            "the listing names the whole checkout: {argv}"
        );
    }
}

#[test]
fn a_listing_of_the_checkout_s_names_that_fails_is_a_tool_failure() {
    let scratch = Scratch::new("surface");
    let environ = stand_in(&scratch, "echo ' fatal: not a repository ' >&2\nexit 3");
    assert_eq!(
        refused(check_names(&scratch.0, &environ)),
        (
            Code::ToolFailure,
            "git ls-files cannot list the checkout's names: git exited 3: fatal: not a repository"
                .to_owned()
        )
    );
}
