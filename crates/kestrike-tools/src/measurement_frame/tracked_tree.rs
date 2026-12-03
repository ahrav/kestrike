//! Repository-read tests use scratch Git repositories whose Git children run in an environment built
//! by [`isolated`], and stand-ins for Cargo and the lister that log each start.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::OnceLock;

use super::Sources;
use super::test_support::{artifact, printed, shell_word};
use crate::environ::{Environ, set};
use crate::fixtures::tests::script;
use crate::hit_gate::{Kind, Refusal};
use crate::paths::tests::Scratch;

pub(crate) fn environ() -> Environ {
    isolated(std::env::vars_os().collect())
}

/// The process that made the scratch directory of [`no_ignores`], the directory and the empty file
/// in it.
static NO_IGNORES: OnceLock<(u32, PathBuf, PathBuf)> = OnceLock::new();

/// `no_ignores` returns the path of an empty file in a scratch directory that this process makes at
/// the first call and removes when it exits through `exit`. A process that ends another way leaves
/// the directory.
fn no_ignores() -> &'static Path {
    let (_, _, file) = NO_IGNORES.get_or_init(|| {
        let scratch = Scratch::new("no-ignores");
        let file = scratch.0.join("ignore");
        File::create_new(&file).unwrap_or_else(|error| panic!("{}: {error}", file.display()));
        // SAFETY: `remove_no_ignores` is an `extern "C"` function that takes no argument, returns
        // nothing and does not unwind.
        let registered = unsafe { libc::atexit(remove_no_ignores) };
        assert_eq!(registered, 0, "the removal is registered for the exit");
        let directory = scratch.0.clone();
        std::mem::forget(scratch);
        (std::process::id(), directory, file)
    });
    file
}

/// `remove_no_ignores` removes the scratch directory of [`no_ignores`] in the process that made
/// it. A forked child that exits holds the same value under another process id and removes nothing.
extern "C" fn remove_no_ignores() {
    if let Some((owner, directory, _)) = NO_IGNORES.get()
        && *owner == std::process::id()
    {
        let _ = fs::remove_dir_all(directory);
    }
}

/// `isolated` builds the fixture child environment from `environ`. It drops every variable whose
/// name starts with `GIT_`, so the starter's repository selection, configuration variables and hooks
/// path stay out. It also removes `PYTHONEXECUTABLE` and `__PYVENV_LAUNCHER__`, which affect how
/// Python locates the interpreter. It then bypasses the user's and the system's Git configuration,
/// names the empty file of [`no_ignores`] as `core.excludesFile` through Git's configuration
/// variables, bounds repository discovery at the scratch root, gives `git init` an empty template to
/// prevent template hooks from entering the fixture, and sets the C locale. Git reads the ignore
/// file under `XDG_CONFIG_HOME` or `HOME` only where no configuration names an excludes file, so a
/// Git child in this environment ignores a path by the tree's own ignore files alone.
pub(crate) fn isolated(mut environ: Environ) -> Environ {
    environ.retain(|(name, _)| {
        !name.as_encoded_bytes().starts_with(b"GIT_")
            && name != "PYTHONEXECUTABLE"
            && name != "__PYVENV_LAUNCHER__"
    });
    set(&mut environ, "GIT_CONFIG_GLOBAL", "/dev/null".into());
    set(&mut environ, "GIT_CONFIG_NOSYSTEM", "1".into());
    set(&mut environ, "GIT_CONFIG_COUNT", "1".into());
    set(&mut environ, "GIT_CONFIG_KEY_0", "core.excludesFile".into());
    set(&mut environ, "GIT_CONFIG_VALUE_0", no_ignores().into());
    let scratch_root = std::env::temp_dir()
        .canonicalize()
        .expect("the temporary directory resolves");
    set(&mut environ, "GIT_CEILING_DIRECTORIES", scratch_root.into());
    set(&mut environ, "GIT_TEMPLATE_DIR", "".into());
    set(&mut environ, "LC_ALL", "C".into());
    environ
}

pub(crate) fn refused(result: Result<impl std::fmt::Debug, Refusal>) -> (Kind, String) {
    let refusal = result.expect_err("the call refuses");
    (refusal.kind(), refusal.sentence().to_string())
}

/// `started` prepares `git -C <root>` in `environ`, the form of every Git the tests' support starts.
pub(crate) fn started(root: &Path, environ: &Environ) -> Command {
    let mut git = crate::git::command(environ, "git");
    git.arg("-C").arg(root);
    git
}

pub(crate) fn git(root: &Path, args: &[&str]) -> Output {
    ran(root, &environ(), args)
}

fn ran(root: &Path, environ: &Environ, args: &[&str]) -> Output {
    let output = started(root, environ)
        .args(args)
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
    planted(root, &environ());
}

fn planted(root: &Path, environ: &Environ) {
    ran(root, environ, &["init", "--quiet"]);
    ran(root, environ, &["add", "--all"]);
}

pub(crate) fn repository(label: &str, files: &[(&str, &[u8])]) -> Scratch {
    repository_in(label, files, &environ())
}

/// `repository_in` is [`repository`] with `environ` as the environment of its Git children.
pub(crate) fn repository_in(label: &str, files: &[(&str, &[u8])], environ: &Environ) -> Scratch {
    let scratch = Scratch::new(label);
    for (path, bytes) in files {
        let path = scratch.0.join(path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("the file's directory is made");
        }
        fs::write(&path, bytes).expect("the file is written");
    }
    planted(&scratch.0, environ);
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
    script(
        &cargo,
        &format!(
            "#!/bin/sh\necho cargo >> {}\n/usr/bin/pwd -P >> {}\n{}\n",
            shell_word(&log),
            shell_word(&places),
            printed(&artifact(&lister))
        ),
    );
    script(
        &lister,
        &format!(
            "#!/bin/sh\necho lister >> {}\n/usr/bin/pwd -P >> {}\n/usr/bin/cat /proc/$$/environ > {}\n/usr/bin/sed -n 's/^\\(pub [a-z]* [A-Za-z]*\\).*/production\\titem\\t\\1/p'\n",
            shell_word(&log),
            shell_word(&places),
            shell_word(&lister_environ)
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

#[cfg(test)]
#[path = "tracked_tree_tests.rs"]
mod tests;
