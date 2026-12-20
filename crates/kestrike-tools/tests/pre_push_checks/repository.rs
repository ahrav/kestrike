//! A scratch repository for the rows that read Git, and the child that reads it. A row builds its
//! repository in the test process, then starts this test executable again for the same test with
//! [`ROLE`] set, in the repository and in its environment alone, so the library's Git reads find the
//! scratch repository and the row's environment, and the test process's own working directory and
//! environment stay as they are. The child reads the row's values from variables named `ROW_<name>`.

use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder};
use std::os::unix::fs::{DirBuilderExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use crate::restart::{expect_child, started_again, unclaimed};
#[cfg(target_os = "linux")]
use crate::review_workflow::LIMIT;
use crate::scratch_support::{judged, refused_with_nothing_made};

/// The child uses the environment variable named by `ROLE` to locate and remove the row's start token.
const ROLE: &str = "KESTRIKE_PRE_PUSH_ROW";
const PASSED: &str = "the row's child passed: ";

pub const ZERO: &str = "0000000000000000000000000000000000000000";

/// The variables of the test process that a child of the repository keeps: `PATH` alone, by which
/// a child finds `git` and the programs that git and a row's child start. Every other variable of
/// the test process stays out of the children, its Git, code-host and row variables among them;
/// [`Repository::made`] sets the repository's own Git variables beside it.
const KEPT: [&str; 1] = ["PATH"];

/// The stub every check script of the fixtures holds; the library starts no check, so its text is inert.
pub const STUB: &str = "import sys\nsys.exit(0)\n";

/// `child` returns the row's values when this process is the child of a row.
pub fn child() -> Option<Values> {
    started_again(ROLE).map(|_| Values)
}

/// The values a row passed to its child.
pub struct Values;

impl Values {
    /// `get` reads the value `name`.
    pub fn get(&self, name: &str) -> String {
        std::env::var(format!("ROW_{name}")).unwrap_or_else(|_| panic!("the row passes {name}"))
    }
}

/// A repository of its own in a new directory of mode 0700, which drop removes, with an environment
/// that keeps the caller's Git configuration and identity out. [`Repository::new`] and
/// [`Repository::of`] make that directory under the scratch root, and [`Repository::under`] under
/// the root its caller passes; each root is taken as [`judged`] returns it.
pub struct Repository {
    temp: PathBuf,
    pub top: PathBuf,
    env: Vec<(OsString, OsString)>,
}

impl Drop for Repository {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.temp);
    }
}

impl Repository {
    /// `new` makes an empty repository on the branch `main`, in a directory it creates under a name no
    /// other entry holds; a name another entry holds is left alone and the next is tried.
    pub(in crate::pre_push_checks) fn new(name: &str) -> Self {
        Self::made(crate::scratch_support::scratch_root(), name, &[])
    }

    /// `of` is [`Repository::new`] with the object format `format`, `sha1` or `sha256`.
    pub(in crate::pre_push_checks) fn of(name: &str, format: &str) -> Self {
        let format = format!("--object-format={format}");
        Self::made(crate::scratch_support::scratch_root(), name, &[&format])
    }

    /// `under` is [`Repository::new`] with its directory under `root`, which [`Repository::made`]
    /// judges as it judges the scratch root. Every target builds `under`.
    pub fn under(root: &Path, name: &str) -> Self {
        Self::made(root, name, &[])
    }

    /// `made` is [`Repository::new`] under `root` with `options` added to `git init`. Ahead of its
    /// first directory it holds `name` to one fragment of a file's name and passes `root` to
    /// [`judged`]; the repository's directory stands under the resolved root that call returns.
    ///
    /// # Panics
    ///
    /// `made` panics where `name` is empty or holds another character than an ASCII lowercase
    /// letter, an ASCII digit and `-`, so that no separator and no dot reaches the directory's
    /// name, and where [`judged`] refuses `root`. Neither panic leaves an entry under `root`.
    fn made(root: &Path, name: &str, options: &[&str]) -> Self {
        let fragment = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
        assert!(
            !name.is_empty() && name.chars().all(fragment),
            "the repository's name {name:?} is empty or holds another character than an ASCII \
             lowercase letter, an ASCII digit and '-'"
        );
        let root = judged(root);
        let temp = (0..1000)
            .map(|at| {
                root.join(format!(
                    "kestrike-pre-push-{name}-{}-{at}",
                    std::process::id()
                ))
            })
            .find(|temp| DirBuilder::new().mode(0o700).create(temp).is_ok())
            .expect("a new scratch directory is made");
        let top = temp.join("repo");
        super::push::directory(&top, 0o755);
        let mut env: Vec<(OsString, OsString)> = std::env::vars_os()
            .filter(|(key, _)| KEPT.iter().any(|kept| key == *kept))
            .collect();
        for (key, value) in [
            ("GIT_CONFIG_NOSYSTEM", OsString::from("1")),
            ("GIT_CONFIG_GLOBAL", temp.join("global").into_os_string()),
            ("GIT_CEILING_DIRECTORIES", temp.clone().into_os_string()),
            ("GIT_ATTR_NOSYSTEM", OsString::from("1")),
            ("XDG_CONFIG_HOME", temp.join("config").into_os_string()),
            ("GIT_AUTHOR_NAME", OsString::from("t")),
            ("GIT_AUTHOR_EMAIL", OsString::from("t@example.com")),
            ("GIT_COMMITTER_NAME", OsString::from("t")),
            ("GIT_COMMITTER_EMAIL", OsString::from("t@example.com")),
        ] {
            env.push((OsString::from(key), value));
        }
        let repository = Self { temp, top, env };
        repository.git(&[&["init", "-q", "-b", "main", "--template="], options].concat());
        super::push::unpacked(&repository.top);
        repository
    }

    /// `command` starts `program` in the repository with the repository's environment alone.
    pub fn command(&self, program: impl AsRef<OsStr>) -> Command {
        let mut command = Command::new(program);
        command
            .env_clear()
            .envs(self.env.iter().cloned())
            .current_dir(&self.top);
        command
    }

    /// `run` runs `git args paths` in `directory` with the repository's environment alone, fails
    /// the row unless git passes, and returns git's standard output as git wrote it. A path goes
    /// to git as an `OsStr`, as the file system holds it, so a name outside UTF-8 reaches git
    /// whole. It is the fixture's one start of a git that must pass: [`Repository::git`] and the
    /// review workflow's case on real git call it.
    ///
    /// On Linux git runs under the test support's bounded start with [`LIMIT`], the bound of the
    /// review workflow's children. A git that runs past it is killed with its process group, and
    /// the panic of that start names the limit and the command with its arguments; a git that
    /// ends by itself with another status than 0 fails the row by its arguments and its standard
    /// error. On every other target git runs under no bound.
    pub fn run(&self, directory: &Path, args: &[&str], paths: &[&Path]) -> Vec<u8> {
        let mut command = self.command("git");
        command.current_dir(directory).args(args).args(paths);
        #[cfg(target_os = "linux")]
        let output = crate::restart::bounded(command, LIMIT);
        #[cfg(not(target_os = "linux"))]
        let output = command.output().expect("git starts");
        let failure = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "git {args:?} {paths:?}: {failure}");
        output.stdout
    }

    /// `git` runs `git args` in the repository through [`Repository::run`] and returns its trimmed
    /// standard output.
    pub fn git(&self, args: &[&str]) -> String {
        String::from_utf8(self.run(&self.top, args, &[]))
            .expect("git writes UTF-8")
            .trim()
            .to_owned()
    }

    /// `commit` writes each file, stages it, commits, and returns the commit.
    pub fn commit(&self, files: &[(&str, &str)]) -> String {
        for (name, content) in files {
            let path = self.top.join(name);
            super::push::directory(path.parent().expect("a file has a parent"), 0o755);
            fs::write(path, content).expect("the file is written");
            self.git(&["add", "--", name]);
        }
        self.git(&["commit", "-q", "--allow-empty", "-m", "change"]);
        self.git(&["rev-parse", "HEAD"])
    }

    /// `link` commits `name` as a link to `target` in place of what stood there, and returns the commit.
    pub fn link(&self, name: &str, target: &str) -> String {
        let path = self.top.join(name);
        if path.symlink_metadata().is_ok() {
            self.git(&["rm", "-rq", "--", name]);
        }
        super::push::directory(path.parent().expect("a link has a parent"), 0o755);
        symlink(target, &path).expect("the link is made");
        self.git(&["add", "--", name]);
        self.git(&["commit", "-q", "-m", "link"]);
        self.git(&["rev-parse", "HEAD"])
    }

    /// `set` gives the child's environment `name` with `value`.
    pub fn set(&mut self, name: &str, value: &str) {
        self.env.retain(|(key, _)| key != name);
        self.env.push((OsString::from(name), OsString::from(value)));
    }

    /// `in_child` starts this test executable again for the test `id` in the repository, with `values`
    /// passed as `ROW_<name>` variables, fails the row unless that run passes, and returns the run's output.
    pub fn in_child(&self, id: &str, values: &[(&str, &str)]) -> Output {
        self.in_child_at(&self.top, id, values)
    }

    /// `in_child_at` is [`Repository::in_child`] with the child started in `dir`.
    pub fn in_child_at(&self, dir: &Path, id: &str, values: &[(&str, &str)]) -> Output {
        self.in_child_with(dir, id, values, &[])
    }

    /// `in_child_with` is [`Repository::in_child_at`] with `extra` added to the child's environment alone.
    pub fn in_child_with(
        &self,
        dir: &Path,
        id: &str,
        values: &[(&str, &str)],
        extra: &[(&str, &OsStr)],
    ) -> Output {
        expect_child(&self.temp);
        let mut command =
            self.command(std::env::current_exe().expect("the test executable is known"));
        command
            .envs(extra.iter().copied())
            .current_dir(dir)
            .args(["--exact", id, "--nocapture", "--test-threads", "1"])
            .env(ROLE, &self.temp)
            .envs(
                values
                    .iter()
                    .map(|(name, value)| (format!("ROW_{name}"), *value)),
            )
            .stdin(Stdio::null());
        let output = command.output().expect("the test executable starts");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let shown = format!(
            "{id}: {}\n{stdout}{}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.status.success(), "{shown}");
        assert!(stdout.contains("1 passed"), "{shown}");
        assert!(!unclaimed(&self.temp), "the child left its token: {shown}");
        println!("{PASSED}{id}");
        output
    }
}

pub use crate::case_id as id;

/// A root that resolves, through a link, to a directory whose physical grandparent takes its
/// group's writes is refused by the constructor itself, ahead of its first directory: the panic
/// opens with the words of the shared judgment and names the physical grandparent, and the root
/// holds no entry and keeps the modification time the case gave it. A second root of the same
/// shape under a private grandparent takes the repository, which stands in the resolved root and
/// answers git. The lineage of each link as it is spelled holds no shared directory, so both rows
/// hold only where the root is resolved ahead of its judgment.
#[test]
fn a_root_whose_grandparent_a_group_can_write_is_refused_ahead_of_the_first_directory() {
    let own = crate::scratch_support::Own::new();
    let rooted = |mode: u32| {
        let grandparent = own.directory(&format!("{mode:o}"), mode);
        own.directory(&format!("{mode:o}/holder"), 0o700);
        let root = own.directory(&format!("{mode:o}/holder/root"), 0o700);
        let link = own.0.join(format!("link-{mode:o}"));
        symlink(&root, &link).expect("the link is made");
        (grandparent, root, link)
    };
    let (shared, root, link) = rooted(0o770);
    let said = refused_with_nothing_made(&root, || Repository::under(&link, "refused"));
    assert!(
        said.starts_with("another user owns or can write") && said.contains(&format!("{shared:?}")),
        "the refusal names {shared:?}: {said}"
    );
    let (_, root, link) = rooted(0o700);
    let taken = Repository::under(&link, "taken");
    assert_eq!(
        taken.top.parent().and_then(Path::parent),
        Some(root.as_path()),
        "the repository stands under the resolved root"
    );
    let entries = fs::read_dir(&root).expect("the root lists").count();
    assert_eq!(entries, 1, "the repository's directory stands in the root");
    assert_eq!(taken.git(&["rev-parse", "--is-inside-work-tree"]), "true");
}

/// A name that is not one fragment of a file's name is refused ahead of the first directory: a
/// name of two components, `..`, the empty name, and a name with a capital letter, an underscore,
/// a blank or a letter outside ASCII. Behind each refusal the root holds no entry and keeps the
/// modification time the
/// case gave it. A name with a separator would put the repository below another directory than
/// the root, and one with `..` between separators outside the root. Each of the three constructors
/// refuses such a name with the same sentence.
#[test]
fn a_name_that_is_not_one_fragment_of_a_file_s_name_is_refused_with_no_directory_made() {
    let sentence = |name: &str| {
        format!(
            "the repository's name {name:?} is empty or holds another character than an ASCII \
             lowercase letter, an ASCII digit and '-'"
        )
    };
    let own = crate::scratch_support::Own::new();
    let root = own.directory("root", 0o700);
    for name in [
        "two/components",
        "..",
        "",
        "Capital",
        "under_score",
        "a blank",
        "\u{e9}",
    ] {
        let said = refused_with_nothing_made(&root, || Repository::under(&root, name));
        assert_eq!(said, sentence(name));
    }
    let constructors: [fn() -> Repository; 2] = [
        || Repository::new("Capital"),
        || Repository::of("Capital", "sha1"),
    ];
    for constructor in constructors {
        let refused = std::panic::catch_unwind(constructor).err();
        let said = refused.and_then(|payload| payload.downcast_ref::<String>().cloned());
        assert_eq!(said, Some(sentence("Capital")));
    }
}

/// A child of the repository gets `PATH` with the test process's value and the nine variables the
/// repository sets itself, and no other variable of the test process, which holds at least one
/// more. The child here is `env`, which prints the environment it was started with.
#[test]
fn a_child_of_the_repository_keeps_path_alone_of_the_test_process_s_environment() {
    let own = crate::scratch_support::Own::new();
    let repository = Repository::under(&own.0, "kept");
    let more = std::env::vars_os().any(|(name, _)| name != "PATH");
    assert!(more, "the test process holds a variable beside PATH");
    let listed = repository.command("/usr/bin/env").output();
    let listed = String::from_utf8(listed.expect("env starts").stdout).expect("env writes text");
    let mut names: Vec<&str> = listed
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(name, _)| name)
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "GIT_ATTR_NOSYSTEM",
            "GIT_AUTHOR_EMAIL",
            "GIT_AUTHOR_NAME",
            "GIT_CEILING_DIRECTORIES",
            "GIT_COMMITTER_EMAIL",
            "GIT_COMMITTER_NAME",
            "GIT_CONFIG_GLOBAL",
            "GIT_CONFIG_NOSYSTEM",
            "PATH",
            "XDG_CONFIG_HOME",
        ]
    );
    let path = std::env::var("PATH").expect("the test process has a PATH of text");
    assert!(
        listed.lines().any(|line| line == format!("PATH={path}")),
        "the child's PATH is the test process's: {listed}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn the_row_variable_over_an_empty_directory_still_starts_the_row_s_child() {
    for case in [
        "pre_push_checks::guard::a_link_under_chaos_fails_the_push",
        "pre_push_checks::guard::an_unchanged_chaos_tree_over_a_known_remote_commit_reads_no_record",
    ] {
        let ran = crate::restart::without_token(case, &[ROLE]);
        let stdout = ran.passed();
        assert!(
            stdout.contains(&format!("{PASSED}{case}\n")),
            "{}",
            ran.shown
        );
    }
}
