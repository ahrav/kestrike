//! Most cases build their own Git repository under [`scratch_root`], which [`Repo`] holds, and start
//! the built binary in it. The checkout case scans the checkout the executable was built from, and the
//! descriptors case calls the library's scan in a child of the test executable, in a [`Repo`].

mod command;
mod descriptors;
mod inputs;
mod manifests;
mod profile;
mod reference;

use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::paths::tests::Scratch;
use crate::pre_push_checks::push::{BINARY, Run, finished, spawn_with_input};
use crate::scratch_support::scratch_root;

pub const TOOL: &str = "scan-research-artifacts";

pub const HINT: &str = "AGENTS.md states the rule under \"What gets committed\", and \
                        verification/end-to-end-benchmarks.json admits an end-to-end benchmark by name \
                        with its reason\n";

const ALLOWED: &str = "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n[lib]\nbench = false\n\n\
                           [[bin]]\nname = \"demo\"\nbench = false\n\n[[test]]\nname = \"worker\"\n\
                           path = \"src/worker.rs\"\nharness = false\n";

/// The sign that opens an attribute. The cases join it to the rest of an attribute line at run time,
/// so the complete attribute line appears only in the scratch repository.
pub const HASH: &str = "#";

/// A scratch directory of the checked helper, which tries to remove it when the value drops and
/// ignores a failed removal, that holds the
/// repository `repo` and the configuration file its Git commands read; `env` is the environment
/// each child starts in. `temp` is the directory's path.
pub struct Repo {
    pub temp: PathBuf,
    pub repo: PathBuf,
    pub env: Vec<(OsString, OsString)>,
    pub base: String,
    _made: Scratch,
}

impl Repo {
    /// `new` makes the scratch directory under the scratch root, with mode 0700 under a free name,
    /// and commits a workspace manifest, a member's manifest and its library as the base.
    pub fn new(name: &str) -> Self {
        let made = Scratch::within(scratch_root(), &format!("artifacts-{name}"));
        let temp = made.0.clone();
        let repo = temp.join("repo");
        DirBuilder::new()
            .mode(0o700)
            .create(&repo)
            .expect("the repository directory is made");
        let mut env: Vec<(OsString, OsString)> = std::env::vars_os()
            .filter(|(key, _)| {
                let key = key.as_bytes();
                !key.starts_with(b"GIT_")
                    && !key.starts_with(b"GITHUB_")
                    && ![
                        &b"LC_ALL"[..],
                        b"LC_MESSAGES",
                        b"LANGUAGE",
                        b"XDG_CONFIG_HOME",
                    ]
                    .contains(&key)
            })
            .collect();
        for (key, value) in [
            ("LC_MESSAGES", OsString::from("C")),
            ("GIT_CONFIG_NOSYSTEM", OsString::from("1")),
            ("GIT_ATTR_NOSYSTEM", OsString::from("1")),
            ("XDG_CONFIG_HOME", temp.join("xdg").into_os_string()),
            ("GIT_CONFIG_GLOBAL", temp.join("global").into_os_string()),
            ("GIT_CEILING_DIRECTORIES", temp.clone().into_os_string()),
            ("GIT_AUTHOR_NAME", OsString::from("t")),
            ("GIT_AUTHOR_EMAIL", OsString::from("t@example.com")),
            ("GIT_COMMITTER_NAME", OsString::from("t")),
            ("GIT_COMMITTER_EMAIL", OsString::from("t@example.com")),
        ] {
            env.push((OsString::from(key), value));
        }
        let mut repo = Self {
            temp,
            repo,
            env,
            base: String::new(),
            _made: made,
        };
        repo.git(&["init", "-q", "-b", "main", "--template="]);
        repo.base = repo.commit(&[
            ("Cargo.toml", "[workspace]\nmembers = [\"crates/*\"]\n"),
            ("crates/demo/Cargo.toml", ALLOWED),
            ("crates/demo/src/lib.rs", "\n"),
        ]);
        repo
    }

    pub fn command(&self, program: impl AsRef<OsStr>) -> Command {
        let mut command = Command::new(program);
        command
            .env_clear()
            .envs(self.env.iter().cloned())
            .current_dir(&self.repo);
        command
    }

    pub fn git<S: AsRef<OsStr>>(&self, args: &[S]) -> String {
        let output = crate::git_support::unmaintained(
            &mut self.command(crate::git_support::git_under(&self.env)),
        )
        .args(args)
        .output()
        .expect("git starts");
        assert!(
            output.status.success(),
            "git {:?}: {}",
            args.iter().map(AsRef::as_ref).collect::<Vec<_>>(),
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout)
            .expect("git writes UTF-8")
            .trim()
            .to_owned()
    }

    pub fn write(&self, name: &[u8], content: &[u8]) {
        let path = self.repo.join(OsStr::from_bytes(name));
        fs::create_dir_all(path.parent().expect("a file has a parent"))
            .expect("the parent is made");
        fs::write(path, content).expect("the file is written");
    }

    pub fn commit<N: AsRef<[u8]>, C: AsRef<[u8]>>(&self, files: &[(N, C)]) -> String {
        for (name, content) in files {
            self.write(name.as_ref(), content.as_ref());
            self.git(&[
                OsStr::new("add"),
                OsStr::new("--"),
                OsStr::from_bytes(name.as_ref()),
            ]);
        }
        self.git(&["commit", "-q", "-m", "change"]);
        self.git(&["rev-parse", "HEAD"])
    }

    /// `stage` sets the index entry for `path` to `mode` and `object`; the work tree stays as it is.
    pub fn stage(&self, mode: &str, object: &str, path: &[u8]) {
        let mut entry = format!("{mode},{object},").into_bytes();
        entry.extend_from_slice(path);
        self.git(&[
            OsStr::new("update-index"),
            OsStr::new("--add"),
            OsStr::new("--cacheinfo"),
            &OsString::from_vec(entry),
        ]);
    }

    pub fn blob(&self, content: &[u8]) -> String {
        let file = self.temp.join("blob");
        fs::write(&file, content).expect("the blob's content is written");
        self.git(&[
            OsStr::new("hash-object"),
            OsStr::new("-w"),
            file.as_os_str(),
        ])
    }

    /// `tree` stores `(mode, name, object id)` rows in the given order and returns the tree ID.
    /// `git hash-object --literally` stores the bytes unchecked, so a case can write a tree that
    /// `git fsck` refuses.
    pub fn tree(&self, rows: &[(&str, &[u8], &str)]) -> String {
        let mut bytes = Vec::new();
        for (mode, name, id) in rows {
            bytes.extend_from_slice(mode.as_bytes());
            bytes.push(b' ');
            bytes.extend_from_slice(name);
            bytes.push(0);
            let digit = |at: usize| u8::from_str_radix(&id[at..at + 2], 16);
            let digits = (0..id.len()).step_by(2).map(digit);
            bytes.extend(digits.map(|digit| digit.expect("an object id is hexadecimal")));
        }
        let file = self.temp.join("tree");
        fs::write(&file, &bytes).expect("the tree's bytes are written");
        self.git(&[
            OsStr::new("hash-object"),
            OsStr::new("-t"),
            OsStr::new("tree"),
            OsStr::new("--literally"),
            OsStr::new("-w"),
            file.as_os_str(),
        ])
    }

    pub fn tool(&self, args: &[&str], cwd: &Path) -> Command {
        let mut command = self.command(BINARY);
        command
            .arg(&self.temp)
            .arg(TOOL)
            .args(args)
            .current_dir(cwd);
        command
    }

    pub fn scan_in(&self, args: &[&str], cwd: &Path) -> Run {
        finished(spawn_with_input(&mut self.tool(args, cwd), ""))
    }

    pub fn scan(&self, args: &[&str]) -> Run {
        self.scan_in(args, &self.repo)
    }

    pub fn refused(&self, lines: &[&str]) {
        assert_refused(
            &self.scan(&[]),
            &self.git(&["rev-parse", "HEAD"]),
            lines,
            "",
        );
    }

    pub fn passes(&self) {
        let run = self.scan(&[]);
        assert_eq!(
            (run.code, run.stdout.as_str(), run.stderr.as_str()),
            (Some(0), "", "")
        );
    }
}

/// `assert_refused` asserts that `run` exits 1 with exactly `lines` on standard output, each behind
/// `refuses `, and the summary of `commit` on standard error; `context` names the run in a failure.
pub fn assert_refused(run: &Run, commit: &str, lines: &[&str], context: &str) {
    let expected: String = lines
        .iter()
        .map(|line| format!("refuses {line}\n"))
        .collect();
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (Some(1), expected.as_str()),
        "{context}: {}",
        run.stderr
    );
    assert_eq!(run.stderr, summary(commit, lines.len()), "{context}");
}

/// `summary` is the line the scan writes behind `count` refusals of the commit `head`.
pub fn summary(head: &str, count: usize) -> String {
    format!("{TOOL}: {} holds {count} refused; {HINT}", &head[..12])
}
