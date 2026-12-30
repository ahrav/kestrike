//! Repository-read tests use scratch Git repositories whose Git children run in an environment built
//! by [`isolated`], and stand-ins for Cargo and the lister that log each start.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};

use super::Sources;
use super::test_support::{artifact, printed, shell_word};
use crate::environ::{Environ, set};
use crate::fixtures::tests::script;
use crate::hit_gate::{Kind, Refusal};
use crate::paths::tests::Scratch;

pub(crate) fn environ() -> Environ {
    isolated(std::env::vars_os().collect())
}

/// `isolated` builds the fixture child environment from `environ`. It drops every variable whose
/// name starts with `GIT_`, so the starter's repository selection, configuration variables and hooks
/// path stay out. It then bypasses the user's and the system's Git configuration,
/// names `/dev/null` as `core.excludesFile` through Git's configuration variables, bounds
/// repository discovery at the scratch root, gives `git init` an empty template to prevent template
/// hooks from entering the fixture, and sets the C locale. Git reads the ignore file under
/// `XDG_CONFIG_HOME` or `HOME` only where no configuration names an excludes file, so a Git child
/// in this environment ignores a path by the tree's own ignore files alone.
pub(crate) fn isolated(mut environ: Environ) -> Environ {
    environ.retain(|(name, _)| !name.as_encoded_bytes().starts_with(b"GIT_"));
    set(&mut environ, "GIT_CONFIG_GLOBAL", "/dev/null".into());
    set(&mut environ, "GIT_CONFIG_NOSYSTEM", "1".into());
    set(&mut environ, "GIT_CONFIG_COUNT", "1".into());
    set(&mut environ, "GIT_CONFIG_KEY_0", "core.excludesFile".into());
    set(&mut environ, "GIT_CONFIG_VALUE_0", "/dev/null".into());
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

/// `output` runs `git -C <root> <args>` in `environ`, the form of every Git the tests' support starts.
pub(crate) fn output<S: AsRef<OsStr>>(root: &Path, environ: &Environ, args: &[S]) -> Output {
    let started = crate::git::spawned(environ, "git", |git| {
        git.arg("-C")
            .arg(root)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(())
    });
    started
        .and_then(Child::wait_with_output)
        .expect("git starts")
}

pub(crate) fn git(root: &Path, args: &[&str]) -> Output {
    ran(root, &environ(), args)
}

/// `answer` is what Git prints for `args` in `root`, without the white space at its ends.
pub(crate) fn answer(root: &Path, args: &[&str]) -> String {
    String::from_utf8(git(root, args).stdout)
        .expect("Git's answer is UTF-8")
        .trim()
        .to_owned()
}

/// `annotated` makes the annotated tag `name` of `object` in `root` and returns the id of the tag
/// object. `commit` is the commit the tag ends at, which differs from `object` for a tag of a tag.
/// Git's own answers hold the id to its kind and to that commit: `cat-file -t` reads `tag`, and
/// `rev-parse` of `<id>^{commit}` prints `commit`. The tagger and its date are fixed, so the id
/// repeats for the same name, message and object.
pub(crate) fn annotated(root: &Path, name: &str, object: &str, commit: &str) -> String {
    let mut dated = environ();
    set(
        &mut dated,
        "GIT_COMMITTER_DATE",
        "2000-01-01T00:00:00+00:00".into(),
    );
    let identity = ["-c", "user.name=case", "-c", "user.email=case@example.com"];
    let tag = ["tag", "-a", "-m", name, name, object];
    ran(root, &dated, &[&identity[..], &tag[..]].concat());
    let id = answer(root, &["rev-parse", &format!("refs/tags/{name}")]);
    assert_eq!(answer(root, &["cat-file", "-t", &id]), "tag", "{name}");
    assert_eq!(
        answer(root, &["rev-parse", &format!("{id}^{{commit}}")]),
        commit,
        "{name}"
    );
    id
}

fn ran(root: &Path, environ: &Environ, args: &[&str]) -> Output {
    let output = output(root, environ, args);
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

/// `fed` is what Git prints for `args` in `root` with `input` as its standard input, without the
/// white space at its ends.
pub(crate) fn fed(root: &Path, args: &[&str], input: &[u8]) -> String {
    use std::io::Write;
    let mut child = crate::git::spawned(&environ(), "git", |git| {
        git.arg("-C")
            .arg(root)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(())
    })
    .expect("git starts");
    let mut input_pipe = child.stdin.take().expect("the input is a pipe");
    input_pipe.write_all(input).expect("the input is written");
    drop(input_pipe);
    let output = child.wait_with_output().expect("git ends");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .expect("Git's answer is UTF-8")
        .trim()
        .to_owned()
}

/// `unread` makes two commits in `root`, a repository of SHA-1 ids, below which Git cannot read a
/// tree, and returns their ids. The root tree of the first names a tree the store lacks as
/// `verification`, beside the file `kept` with the bytes `kept` and a line feed. The second is a
/// commit object whose root tree the store lacks. `mktree --missing` and `hash-object -w` add
/// objects to the store and take none from it.
pub(crate) fn unread(root: &Path) -> [String; 2] {
    let kept = fed(root, &["hash-object", "-w", "--stdin"], b"kept\n");
    let entries = format!(
        "040000 tree {}\tverification\n100644 blob {kept}\tkept\n",
        "1".repeat(40)
    );
    let tree = fed(root, &["mktree", "--missing"], entries.as_bytes());
    let identity = ["-c", "user.name=case", "-c", "user.email=case@example.com"];
    let made = ["commit-tree", "-m", "Name an absent tree", &tree];
    let below = answer(root, &[&identity[..], &made[..]].concat());
    let body = format!(
        "tree {}\nauthor case <case@example.com> 946684800 +0000\n\
         committer case <case@example.com> 946684800 +0000\n\nName an absent root tree\n",
        "2".repeat(40)
    );
    let rootless = fed(
        root,
        &["hash-object", "-t", "commit", "-w", "--stdin"],
        body.as_bytes(),
    );
    [below, rootless]
}

pub(crate) fn tracked_tree(root: &Path) {
    planted(root, &environ());
}

/// `damaged` puts the bytes of the loose object `other` in the place of the loose object `id`, in
/// the store of `root`, a scratch repository of the case's own that holds both as loose objects.
/// Git then finds at `id` an object whose bytes have another id.
pub(crate) fn damaged(root: &Path, id: &str, other: &str) {
    let loose = |id: &str| root.join(".git/objects").join(&id[..2]).join(&id[2..]);
    fs::remove_file(loose(id)).expect("the object's file is removed");
    fs::copy(loose(other), loose(id)).expect("the other object's bytes take its place");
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

/// The whole path of the Git that the fixture's environment finds.
pub(crate) fn real_git() -> String {
    let real = String::from_utf8(
        Command::new("/bin/sh")
            .args(["-c", "command -v git"])
            .env_clear()
            .envs(environ())
            .output()
            .expect("the shell starts")
            .stdout,
    )
    .expect("the path of Git is UTF-8");
    let real = real.trim();
    assert!(
        real.starts_with('/'),
        "Git is found by a whole path: {real}"
    );
    real.to_owned()
}

/// `git_stand_in` writes a `git` into `directory` and returns the fixture's environment with that
/// directory first on its `PATH`. The stand-in appends its arguments as one line to `log`, ends as
/// `answers`, the arms of a shell `case` over those arguments, say, and runs the real Git for a
/// start that no arm ends.
pub(crate) fn git_stand_in(directory: &Path, log: &Path, answers: &str) -> Environ {
    let real = real_git();
    script(
        &directory.join("git"),
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> {}\ncase \"$*\" in\n{answers}\nesac\nexec {} \"$@\"\n",
            shell_word(log),
            shell_word(&real)
        ),
    );
    let mut environ = environ();
    let path = crate::environ::get(&environ, "PATH")
        .cloned()
        .unwrap_or_default();
    let mut joined = directory.as_os_str().to_owned();
    joined.push(":");
    joined.push(path);
    crate::environ::set(&mut environ, "PATH", joined);
    environ
}

pub(crate) struct StandIns {
    pub(crate) cargo: PathBuf,
    pub(crate) lister: PathBuf,
    pub(crate) log: PathBuf,
    pub(crate) places: PathBuf,
    pub(crate) lister_environ: PathBuf,
}

/// On each invocation, `cargo` emits one `compiler-artifact` record for `source-anchors` with `lister` as
/// the executable, and `lister` prints a production item row for each input line `pub <keyword> <name>`
/// whose `<name>`, the longest run of ASCII letters, digits and underscores, ends the line or
/// precedes an ASCII byte. It runs `sed` under the C locale with `POSIXLY_CORRECT` unset, so
/// `\x80-\xff` is the byte range 0x80 through 0xff.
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
            "#!/bin/sh\necho lister >> {}\n/usr/bin/pwd -P >> {}\n/usr/bin/cat /proc/$$/environ > {}\nunset POSIXLY_CORRECT\nLC_ALL=C /usr/bin/sed -n 's/^\\(pub [a-z]* [A-Za-z0-9_]*\\)\\([^A-Za-z0-9_\\x80-\\xff].*\\)\\?$/production\\titem\\t\\1/p'\n",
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
