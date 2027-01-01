//! The scratch state of one recorded row or case: a directory of its own under the scratch root with the
//! stand-ins of [`super::standins`], the package directory, the executables the build names and a Git
//! repository `tree`. The row's `artifacts` member selects a file at `artifacts` (`parent-file`), a taken
//! directory or file at `artifacts/`[`TAKEN`] (`taken-dir` or `taken-file`), or no artifacts entry
//! (member absent). Dropping the state removes the directory.

use std::ffi::OsString;
use std::fs;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::time::Duration;

use kestrike_tools::environ::Environ;
use kestrike_tools::json::{Object, Value};
use kestrike_tools::process::Interrupt;
use kestrike_tools::test_run::{Host, Request, Run};
use kestrike_tools::text::Text;
use regex::Regex;

use super::standins;
use crate::pre_push_checks::push::fresh;
use crate::restart::bounded;
use crate::scratch_support::scratch_root;

const GIT_LIMIT: Duration = Duration::from_secs(60);
pub const LANE: &str = "hardware-p-role-a";
pub const TAKEN: &str = "ci-7-1-hardware-p-role-a";
/// The node name the case writes in place of the marker `<node>`.
pub const NODE: &str = "test-run-node";
pub const FALLBACK: &str = "local-1-2";

pub struct State {
    pub path: PathBuf,
    pub revision: String,
}

impl State {
    /// `new` makes the state a row's `tree`, `links`, `fifos`, `sockets` and `artifacts` members name,
    /// with `executables` as the name and the bytes of each executable the build can name. It binds each
    /// socket through the opened state directory, at `/proc/self/fd/<descriptor>/<name>`, an address
    /// whose length is independent of the scratch path's; a socket's address holds 107 bytes of path.
    pub fn new(row: &Object, executables: &[(&str, Vec<u8>)]) -> Self {
        let path = fresh(scratch_root(), "test-run-");
        let plain = path.to_str().is_some_and(|path| {
            path.bytes()
                .all(|byte| (byte == b' ' || byte.is_ascii_graphic()) && !b"\"'\\:".contains(&byte))
        });
        assert!(
            plain,
            "the scratch path {} holds a byte outside printable ASCII, a quote, an apostrophe, a \
             backslash or a colon, which the recorded texts and PATH cannot carry as they are",
            path.display()
        );
        standins::install(&path);
        fs::create_dir(path.join("pkg")).expect("the package directory is made");
        for (name, bytes) in executables {
            fs::write(path.join(name), bytes).expect("an executable is written");
        }
        if let Some(Value::Object(links)) = row.get("links") {
            for (name, target) in links.iter() {
                let Value::String(target) = target else {
                    panic!("a link names a text");
                };
                std::os::unix::fs::symlink(target.to_string(), path.join(name.to_string()))
                    .expect("the link is made");
            }
        }
        if let Some(Value::Array(fifos)) = row.get("fifos") {
            for name in fifos {
                let Value::String(name) = name else {
                    panic!("a FIFO is named by a text");
                };
                let mut made = Command::new("/usr/bin/mkfifo");
                made.arg(path.join(name.to_string())).stdin(Stdio::null());
                assert!(
                    bounded(made, GIT_LIMIT).status.success(),
                    "the FIFO is made"
                );
            }
        }
        if let Some(Value::Array(sockets)) = row.get("sockets") {
            let directory = fs::File::open(&path).expect("the state directory opens");
            for name in sockets {
                let Value::String(name) = name else {
                    panic!("a socket is named by a text");
                };
                let short = format!("/proc/self/fd/{}/{name}", directory.as_raw_fd());
                std::os::unix::net::UnixListener::bind(short).expect("the socket is bound");
            }
        }
        let kind = match row.get("tree") {
            Some(Value::String(kind)) => kind.to_string(),
            _ => "clean".to_owned(),
        };
        let revision = repository(&path.join("tree"), &kind);
        let artifacts = path.join("artifacts");
        match row.get("artifacts") {
            Some(Value::String(kind)) if *kind == "parent-file" => {
                fs::write(&artifacts, "").expect("the artifacts file is written");
            }
            Some(Value::String(kind)) if *kind == "taken-dir" => {
                fs::create_dir_all(artifacts.join(TAKEN)).expect("the taken name is made");
            }
            Some(Value::String(kind)) if *kind == "taken-file" => {
                fs::create_dir(&artifacts).expect("the artifacts directory is made");
                fs::write(artifacts.join(TAKEN), "").expect("the taken name is written");
            }
            None => {}
            other => panic!("no arrangement {other:?}"),
        }
        Self { path, revision }
    }
}

impl Drop for State {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

impl State {
    /// `environ` puts `<state>/bin` first in `PATH`, ahead of `/usr/bin` and `/bin`. Git uses
    /// `<state>/tree` as its work tree, skips system configuration, and reads global configuration from
    /// `/dev/null`. The stand-ins require [`standins::SENTINEL`] set to `given`. `environ` sets each
    /// variable of the `extra` object in place of one of the same name, replacing each `<state>` in
    /// their values with the state's path.
    pub fn environ(&self, extra: Option<&Value>) -> Environ {
        let state = self.path.to_str().expect("the scratch path is UTF-8");
        let mut environ: Environ = vec![
            ("PATH".into(), format!("{state}/bin:/usr/bin:/bin").into()),
            ("GIT_DIR".into(), format!("{state}/tree/.git").into()),
            ("GIT_WORK_TREE".into(), format!("{state}/tree").into()),
            ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
            ("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()),
            ("HOME".into(), state.into()),
            (standins::SENTINEL.into(), "given".into()),
        ];
        if let Some(Value::Object(extra)) = extra {
            for (name, value) in extra.iter() {
                let Value::String(value) = value else {
                    panic!("a variable's value is a text");
                };
                kestrike_tools::environ::set(
                    &mut environ,
                    &name.to_string(),
                    OsString::from(value.to_string().replace("<state>", state)),
                );
            }
        }
        environ
    }

    pub fn request(&self, run: Option<&Object>) -> Request {
        let state = self.path.to_str().expect("the scratch path is UTF-8");
        let cargo = match run.and_then(|run| run.get("cargo")) {
            Some(Value::String(cargo)) => cargo.to_string().replace("<state>", state),
            _ => format!("{state}/cargo"),
        };
        let run_id = match run.and_then(|run| run.get("run_id")) {
            Some(Value::String(id)) => Some(id.clone()),
            Some(Value::Null) => None,
            None => Some(Text::from("ci-7")),
            other => panic!("a run id is a text or null, not {other:?}"),
        };
        Request {
            test: Text::from("role-a"),
            package: Text::from("kestrike"),
            cargo: cargo.into(),
            artifacts: self.path.join("artifacts"),
            run_id,
            lane: LANE.to_owned(),
        }
    }

    pub fn run<'a>(
        &self,
        run: Option<&Object>,
        interrupt: &'a Interrupt,
        environ: &'a Environ,
    ) -> Run<'a> {
        Run::new(self.request(run), interrupt, environ)
    }

    pub fn marked(&self, text: &str) -> String {
        text.replace(
            "<state>",
            self.path.to_str().expect("the scratch path is UTF-8"),
        )
        .replace("<revision>", &self.revision)
        .replace("<node>", NODE)
        .replace("<fallback>", FALLBACK)
    }
}

pub fn host(uname: &str, cpu: &str) -> Host {
    let words: Vec<&str> = uname.split(' ').collect();
    Host {
        kernel: Text::from(words[2]),
        architecture: Text::from(words[4]),
        processors: Some(4),
        cpu: Text::from(cpu),
    }
}

/// `published` reads a recorded `artifact.json` as the tool writes it: with the host's members of the
/// tool, with the last name of each path, and, where the record is a release run's, with the LTO setting
/// beside the unit count.
pub fn published(text: &str) -> String {
    static HOST: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?m)^( *)"cpu": (".*"),\n *"uname": "\S+ \S+ (\S+) .* (\S+) \S+"$"#)
            .expect("the pattern compiles")
    });
    static NAMED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?m)^( *"(?:package_root|path)": ")(?:[^"\n]*/)?([^"/\n]+")"#)
            .expect("the pattern compiles")
    });
    static COMMAND: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"("command": ?\[\s*")(?:[^"\n]*/)?([^"/\n]+")"#).expect("the pattern compiles")
    });
    static UNITS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?m)^( *)("CARGO_PROFILE_RELEASE_CODEGEN_UNITS": "16")"#)
            .expect("the pattern compiles")
    });
    let text = if text.contains("\n  \"release\": true,") {
        UNITS.replace(text, "$1$2,\n$1\"CARGO_PROFILE_RELEASE_LTO\": \"false\"")
    } else {
        text.into()
    };
    let host =
        "$1\"architecture\": \"$4\",\n$1\"cpu\": $2,\n$1\"kernel\": \"$3\",\n$1\"processors\": 4";
    let text = HOST.replace_all(&text, host);
    let text = NAMED.replace_all(&text, "$1$2");
    COMMAND.replace_all(&text, "$1$2").into_owned()
}

/// `repository` creates a Git repository at `tree` with one commit of `tracked.txt` dated
/// `2026-01-01T00:00:00Z`, adds an untracked `.cargo/config.toml` for `untracked` and `dirty`, changes
/// `tracked.txt` for `dirty`, adds an untracked `zz ` for `trailing`, and returns the revision.
fn repository(tree: &Path, kind: &str) -> String {
    fs::create_dir(tree).expect("the tree is made");
    fs::write(tree.join("tracked.txt"), "one\n").expect("the tracked file is written");
    git(tree, &["init", "-q"]);
    git(tree, &["add", "tracked.txt"]);
    git(tree, &["commit", "-q", "-m", "init"]);
    if matches!(kind, "untracked" | "dirty") {
        fs::create_dir(tree.join(".cargo")).expect("the directory is made");
        fs::write(
            tree.join(".cargo/config.toml"),
            "[build]\nrustflags = [\"-C\", \"target-cpu=native\"]\n",
        )
        .expect("the untracked file is written");
    }
    if kind == "dirty" {
        fs::write(tree.join("tracked.txt"), "two\n").expect("the tracked file changes");
    }
    if kind == "trailing" {
        fs::write(tree.join("zz "), "x\n").expect("the untracked file is written");
    }
    let head = git(tree, &["rev-parse", "HEAD"]);
    String::from_utf8(head)
        .expect("a revision is UTF-8")
        .trim()
        .to_owned()
}

fn git(tree: &Path, args: &[&str]) -> Vec<u8> {
    let mut command = Command::new("git");
    crate::git_support::unmaintained(&mut command)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "init.defaultBranch=main",
            "-C",
        ])
        .arg(tree)
        .args(args)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", tree.parent().expect("the tree has a parent"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z")
        .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z")
        .stdin(Stdio::null());
    let output = bounded(command, GIT_LIMIT);
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}
