use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::LazyLock;

use super::Sources;
use crate::environ::{Environ, remove, set};
use crate::fixtures::tests::script;
use crate::git::REPOSITORY_VARIABLES;
use crate::hit_gate::{Kind, Refusal};
use crate::paths::tests::Scratch;

/// The test environment isolates repository selection from inherited Git settings and bypasses the
/// user's and system's Git configuration.
pub(crate) fn environ() -> Environ {
    let mut environ: Environ = std::env::vars_os().collect();
    for name in REPOSITORY_VARIABLES {
        remove(&mut environ, name);
    }
    set(&mut environ, "GIT_CONFIG_GLOBAL", "/dev/null".into());
    set(&mut environ, "GIT_CONFIG_NOSYSTEM", "1".into());
    let scratch_root = std::env::temp_dir()
        .canonicalize()
        .expect("the temporary directory resolves");
    set(&mut environ, "GIT_CEILING_DIRECTORIES", scratch_root.into());
    set(&mut environ, "LC_ALL", "C".into());
    environ
}

/// The absolute path of the first executable file named `git` in a directory of this process's `PATH`.
pub(crate) static GIT: LazyLock<PathBuf> = LazyLock::new(|| {
    let path = std::env::var_os("PATH").expect("PATH is set");
    let found = std::env::split_paths(&path)
        .map(|directory| directory.join("git"))
        .find(|candidate| {
            fs::metadata(candidate)
                .is_ok_and(|entry| entry.is_file() && entry.permissions().mode() & 0o111 != 0)
        })
        .expect("git stands on PATH");
    std::path::absolute(found).expect("the path of git is made absolute")
});

pub(crate) fn refused(result: Result<impl std::fmt::Debug, Refusal>) -> (Kind, String) {
    let refusal = result.expect_err("the call refuses");
    (refusal.kind(), refusal.sentence().to_string())
}

pub(crate) fn git(root: &Path, args: &[&str]) -> Output {
    let output = Command::new(&*GIT)
        .arg("-C")
        .arg(root)
        .args(args)
        .env_clear()
        .envs(environ())
        .output()
        .expect("git starts");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

pub(crate) fn tracked_tree(root: &Path) {
    git(root, &["init", "--quiet"]);
    git(root, &["add", "--all"]);
}

pub(crate) fn repository(label: &str, files: &[(&str, &[u8])]) -> Scratch {
    let scratch = Scratch::new(label);
    for (path, bytes) in files {
        let path = scratch.0.join(path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("the file's directory is made");
        }
        fs::write(&path, bytes).expect("the file is written");
    }
    tracked_tree(&scratch.0);
    scratch
}

pub(crate) fn commit(root: &Path, message: &str) -> String {
    git(root, &["add", "--all"]);
    git(
        root,
        &[
            "-c",
            "user.name=case",
            "-c",
            "user.email=case@example.com",
            "commit",
            "--quiet",
            "--no-verify",
            "--allow-empty",
            "-m",
            message,
        ],
    );
    let head = git(root, &["rev-parse", "HEAD"]).stdout;
    String::from_utf8(head)
        .expect("an id is UTF-8")
        .trim()
        .to_owned()
}

pub(crate) fn sources(root: &Path) -> Sources {
    Sources::new(root.to_path_buf(), root.to_path_buf(), environ())
}

pub(crate) struct StandIns {
    pub(crate) cargo: PathBuf,
    pub(crate) lister: PathBuf,
    pub(crate) log: PathBuf,
    pub(crate) places: PathBuf,
    pub(crate) lister_environ: PathBuf,
}

/// On each invocation, `cargo` emits one `compiler-artifact` record for `source-anchors` with `lister` as
/// the executable, and `lister` prints a production item row for each input line `pub <keyword> <name>`.
/// Both append their own name as one line to `log` as they start.
pub(crate) fn stand_ins(directory: &Path) -> StandIns {
    let cargo = directory.join("cargo");
    let lister = directory.join("lister");
    let log = directory.join("starts.log");
    let places = directory.join("places.log");
    let lister_environ = directory.join("lister.environ");
    let shown = lister.to_str().expect("a scratch path is UTF-8");
    assert!(
        !shown.contains(['"', '\\', '\'']),
        "the lister's path needs no escape"
    );
    script(
        &cargo,
        &format!(
            "#!/bin/sh\necho cargo >> '{}'\n/usr/bin/pwd -P >> '{}'\necho '{{\"reason\":\"compiler-artifact\",\"target\":{{\"name\":\"source-anchors\"}},\"executable\":\"{shown}\"}}'\n",
            log.display(),
            places.display()
        ),
    );
    script(
        &lister,
        &format!(
            "#!/bin/sh\necho lister >> '{}'\n/usr/bin/pwd -P >> '{}'\n/usr/bin/cat /proc/$$/environ > '{}'\n/usr/bin/sed -n 's/^\\(pub [a-z]* [A-Za-z]*\\).*/production\\titem\\t\\1/p'\n",
            log.display(),
            places.display(),
            lister_environ.display()
        ),
    );
    StandIns {
        cargo,
        lister,
        log,
        places,
        lister_environ,
    }
}

pub(crate) fn starts(log: &Path) -> Vec<String> {
    match fs::read_to_string(log) {
        Ok(text) => text.lines().map(str::to_owned).collect(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => panic!("{}: {error}", log.display()),
    }
}
