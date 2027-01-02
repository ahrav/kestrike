//! A run's fixture: a scratch directory of its own under `CARGO_TARGET_TMPDIR`, mode 0700, holding a
//! repository whose one file `mode` reads `base`, a plant store, a `post-checkout` hook that records
//! each tree it runs in, and the stand-ins of `campaign`, `cargo`, `rustc` and the test executable.
//! Each plant's patch rewrites `mode`, which the `campaign`, `cargo` and test executable stand-ins
//! read.
//!
//! The store starts with the plants of [`PLANTS`], and [`Fixture::stock`] adds each plant of
//! [`extra`] a run names, so a run checks the plants its case uses. Every Git command of the fixture and
//! of the tool runs with the caller's Git variables removed and the system and global configuration
//! replaced by files of the fixture. The tool runs as `kestrike-tools TOP plant-runner ARGS`, a child
//! process in the checkout. A proof rerun starts the binary Cargo built for this test executable
//! (`CARGO_BIN_EXE_kestrike-tools`) through `/proc/self/exe` as `reproduce-test`, which starts the
//! `cargo` and `rustc` stand-ins of `PATH` and the test executable the `cargo` stand-in names.
//!
//! A `git` stand-in whose case wants the tool signalled sends nothing: it pauses through the shell
//! function of [`Fixture::git_shim`], and its case, which holds the tool as a child it has not reaped,
//! sends the signal ([`Runner::signal_paused`]).
//!
//! A stand-in that sends a signal itself signals one process, the one its case names in the file
//! [`TOOL`] of its directory, through the shell function of [`signal_guard`] alone. The function reads
//! its shell's parent and process group and then sends by number: two steps. It sends only where the
//! named process is the shell's parent and leads the shell's process group, so the number names that
//! process or no process at the send. A stand-in whose starter has ended, a child of the process that
//! adopts orphans, sends nothing.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::json::{self, Object, Value};

use super::repository::{executable, write};
use super::standins::wrapper;
pub(crate) use crate::host_stop_controller::listing_top as names_in;

pub const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");

/// `reproduce-test` asks this `rustc` stand-in for its version during a proof rerun.
const RUSTC: &str = "#!/bin/sh\necho 'rustc 1.99.0 (stand-in)'\n";

/// The file of a case's scratch directory that holds the id of the one process its stand-ins may
/// signal, as decimal digits and a line end.
pub const TOOL: &str = "tool.pid";

/// The shell functions `signal_tool` and `must_signal_tool`, which read the file that `guard_file`
/// names and write a refusal to the file that `guard_failed` names.
const GUARD: &str = r#"signal_tool() {
  guard_tries=0
  while [ ! -f "$guard_file" ] && [ "$guard_tries" -lt 200 ]; do
    sleep 0.05
    guard_tries=$((guard_tries + 1))
  done
  guard_tool=
  guard_self=
  guard_group=
  guard_parent=
  [ -f "$guard_file" ] && read -r guard_tool < "$guard_file"
  case $guard_tool in '' | *[!0-9]* | 0 | 1) return 1;; esac
  while read -r guard_key guard_value; do
    case $guard_key in
      NStgid:) guard_self=$guard_value;;
      NSpgid:) guard_group=$guard_value; break;;
    esac
  done < /proc/self/status
  if [ "$guard_self" != "$$" ]; then
    echo "signal_tool: /proc/self/status names this shell '$guard_self', not $$" >&2
    return 2
  fi
  while read -r guard_key guard_value; do
    case $guard_key in PPid:) guard_parent=$guard_value; break;; esac
  done < /proc/self/status
  [ "$guard_parent" = "$guard_tool" ] || return 1
  [ "$guard_group" = "$guard_tool" ] || return 3
  kill -"$1" "$guard_tool"
}
must_signal_tool() {
  signal_tool "$1"
  guard_status=$?
  [ "$guard_status" -eq 0 ] && return 0
  echo "a stand-in sent no $1: signal_tool returned $guard_status, the file names '$guard_tool', the parent is '$guard_parent', the group is '$guard_group'" >> "$guard_failed"
  exit 1
}
"#;

/// The file of a case's scratch directory that a paused stand-in makes.
pub const PAUSED: &str = "paused";

/// The file of a case's scratch directory whose presence lets a paused stand-in go on.
pub const RESUME: &str = "resume";

/// The shell function `pause_for_signal`, which makes the file that `pause_made` names and waits for
/// the file that `pause_until` names.
const PAUSE: &str = r#"pause_for_signal() {
  : > "$pause_made"
  pause_tries=0
  while [ ! -e "$pause_until" ]; do
    if [ "$pause_tries" -ge 600 ]; then
      echo "a stand-in paused for 30 s and was not let go on" >> "$pause_failed"
      exit 1
    fi
    sleep 0.05
    pause_tries=$((pause_tries + 1))
  done
}
"#;

/// `quoted` is `path` as one word of shell text.
pub fn quoted(path: &Path) -> String {
    let text = path.to_str().expect("a scratch path is UTF-8");
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// `signal_guard` is shell text that defines the functions `signal_tool` and `must_signal_tool` for the
/// stand-ins of `place`. A stand-in calls them in its own shell, not in a subshell.
///
/// `signal_tool NAME` waits at most 10 s for the file [`TOOL`] of `place` and reads the id it holds. It
/// then reads its shell's process group and parent from `/proc/self/status` and, where both are the id
/// of the file, sends the signal `NAME` to that id and returns the status of `kill`.
///
/// The reads and the send are two steps, and the named process can end and be reaped between them. The
/// group pins the number: a shell stays in its process group, and the system gives the id of a process
/// group to no new process while a member of the group lives (POSIX.1-2017, Base Definitions, 4.14
/// Process ID Reuse). At the send the id therefore names the process the shell read as its parent, or
/// no process once that one has been reaped, and then `kill` fails.
///
/// A caller whose stand-in is to send starts the process it names as the leader of the group the
/// stand-in runs in, and keeps that process unreaped across the send as well:
///
/// - the role of the spawn-window case leads its own group, and its test waits for the role only once
///   the stand-in has marked its send or its refusal, or 30 s have passed;
/// - a recording shell of the guard's case leads its own group and runs its stand-in in the foreground,
///   so the shell ends after the stand-in and the case reaps it after that.
///
/// The ended starter of an orphaned stand-in, to which nothing is sent, stays unreaped until the case
/// has reaped the stand-in.
///
/// It sends nothing and returns 1 where the file is absent after the wait, where its line is no decimal
/// number above 1, and where the parent is another process. It sends nothing and returns 3 where the
/// parent is the named process and another process leads the shell's group. It sends nothing and
/// returns 2 where `/proc/self/status` does not name the shell by the one id the shell has for itself,
/// as under a `/proc` of another process namespace, whose ids are that namespace's.
///
/// `must_signal_tool NAME` is `signal_tool NAME` for a stand-in whose case needs the signal: where
/// nothing is sent it appends the status, the id of the file, the parent and the group to the file
/// [`super::standins::FAILED`] of `place` and ends the stand-in with status 1.
///
/// The functions keep their values in variables whose names start with `guard_`; `guard_tool`,
/// `guard_parent` and `guard_group` hold the three ids the last call read.
pub fn signal_guard(place: &Path) -> String {
    format!(
        "guard_file={}\nguard_failed={}\n{GUARD}",
        quoted(&place.join(TOOL)),
        quoted(&place.join(super::standins::FAILED))
    )
}

/// `hand_over` names the process `id` as the one the stand-ins of `place` may signal: it writes the id
/// to a new file beside [`TOOL`] and renames that file to [`TOOL`], so a stand-in reads the whole id or
/// finds no file.
///
/// # Errors
///
/// The staging file exists, or the write or the rename fails.
pub fn hand_over(place: &Path, id: u32) -> std::io::Result<()> {
    let staged = place.join(format!("{TOOL}.new"));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&staged)?;
    file.write_all(format!("{id}\n").as_bytes())?;
    drop(file);
    fs::rename(&staged, place.join(TOOL))
}

/// `end` kills a child that still runs and waits for it.
fn end(child: &mut Child) {
    if let Ok(None) = child.try_wait() {
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// A child process a case holds, which leads a process group of its own. The drop of a child the case
/// has not reaped sends SIGKILL to that group, whose id is the child's while the child is unreaped, and
/// waits for the child, so the child's own children end with it.
pub struct Held {
    child: Child,
    reaped: bool,
}

impl Held {
    /// `leader` starts `command` as the leader of a process group of its own.
    pub fn leader(command: &mut Command) -> Self {
        use std::os::unix::process::CommandExt;
        Self {
            child: command.process_group(0).spawn().expect("the child starts"),
            reaped: false,
        }
    }

    pub fn id(&self) -> u32 {
        self.child.id()
    }

    /// `ended` is the child's status once it has ended, which reaps it.
    pub fn ended(&mut self) -> Option<std::process::ExitStatus> {
        let status = self.child.try_wait().expect("the wait succeeds");
        self.reaped |= status.is_some();
        status
    }

    /// `kill` sends the child SIGKILL and returns the status it ended with.
    pub fn kill(&mut self) -> std::process::ExitStatus {
        self.child.kill().expect("the child is killed");
        let status = self.child.wait().expect("the child ends");
        self.reaped = true;
        status
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        if self.reaped {
            return;
        }
        if let Ok(group) = libc::pid_t::try_from(self.child.id()) {
            // SAFETY: `killpg` takes integers and touches no memory of the caller.
            unsafe { libc::killpg(group, libc::SIGKILL) };
        }
        end(&mut self.child);
    }
}

pub const CAUSE: &str = r#"{"cause": "workload", "evidence": "No run reaches the planted state."}"#;
/// The bytes of the fixture checkout's `Cargo.lock`.
pub const CHECKOUT_LOCK: &str = "# the checkout's resolution\n";

/// A plant of the store: the mode its patch writes, its expected profiles, its `miss_cause` as JSON and
/// the line its patch replaces.
pub type Planted = (
    &'static str,
    &'static [&'static str],
    &'static str,
    &'static str,
);

/// The plants of the default store.
pub const PLANTS: [(&str, Planted); 11] = [
    ("p-catch", ("catch", &["a", "b"], "null", "base")),
    ("p-miss", ("pass", &["a"], CAUSE, "base")),
    ("p-nocause", ("pass", &["a"], "null", "base")),
    (
        "p-noprofile",
        (
            "pass",
            &[],
            r#"{"cause": "environment", "evidence": "No profile runs the file."}"#,
            "base",
        ),
    ),
    ("p-stale", ("pass", &["a"], CAUSE, "other")),
    ("p-nobuild", ("nobuild", &["a"], CAUSE, "base")),
    ("p-alarm", ("alarm", &["a"], CAUSE, "base")),
    ("p-headfail", ("headfail", &["a"], CAUSE, "base")),
    ("p-refuse", ("refuse", &["a"], CAUSE, "base")),
    ("p-other", ("other", &["a"], CAUSE, "base")),
    ("p-short", ("short", &["a"], CAUSE, "base")),
];

/// Plants for the cases of one test each, kept out of the default store: each is `p-<mode>`, sweeps `a`,
/// has a cause and replaces the line `base`.
pub const MODES: [&str; 88] = [
    "panic",
    "hangconfirm",
    "hangseed",
    "catchalarm",
    "second",
    "passthenfail",
    "dup",
    "mismatch",
    "watchdog",
    "rejectseed",
    "history",
    "hang",
    "hangbuild",
    "oddthen",
    "violatehead",
    "lonehead",
    "otherprofile",
    "otherseed",
    "laterfinding",
    "nomanifest",
    "damaged",
    "queued",
    "held",
    "heldnone",
    "heldother",
    "nopass",
    "unreached",
    "nocount",
    "wide",
    "badline",
    "dirlog",
    "deepconfirm",
    "refusedarchive",
    "lock",
    "othermanifest",
    "noid",
    "boolrun",
    "confirmfail",
    "noresult",
    "otherlock",
    "linklock",
    "dirlock",
    "nolock",
    "longlock",
    "hiddenlock",
    "loneline",
    "cutline",
    "disorder",
    "othercampaign",
    "exitone",
    "rootsuspect",
    "statusfail",
    "booltotal",
    "floattotal",
    "oddfinding",
    "notlive",
    "brokenproof",
    "hangproof",
    "relock",
    "growlock",
    "unlock",
    "pintarget",
    "rejectproof",
    "crashproof",
    "replaydiffers",
    "replayonly",
    "badrun",
    "replayunlisted",
    "replaylisted",
    "otherunlisted",
    "manyviolations",
    "nokeys",
    "oddkeys",
    "emptykeys",
    "shortkeys",
    "lowkey",
    "oddpass",
    "twopass",
    "heldrejected",
    "heldomitted",
    "heldmixed",
    "heldpaused",
    "norun",
    "overrun",
    "badbytes",
    "othercounts",
    "historynocount",
    "nowindow",
];

/// Plants that need a signal or leave the proof's worktree or target unfit for every later plant.
pub const APART: [&str; 9] = [
    "p-hang",
    "p-hangconfirm",
    "p-hangseed",
    "p-hangbuild",
    "p-hangproof",
    "p-relock",
    "p-growlock",
    "p-unlock",
    "p-pintarget",
];

/// `extra` is the plant `name` outside the default store, when one is named so.
pub fn extra(name: &str) -> Option<Planted> {
    let planted: Planted = match name {
        "p-gapfirst" => ("gapfirst", &["a", "gap"], CAUSE, "base"),
        "p-gaplast" => ("gaplast", &["a", "gap"], CAUSE, "base"),
        "p-nolockarchive" => ("nolockarchive", &[], CAUSE, "base"),
        "p-slow" => ("pass", &["a", "slow"], CAUSE, "base"),
        "p-catchbroken" => ("catchbroken", &["a", "ghost"], CAUSE, "base"),
        "p-replayelsewhere" => ("replayelsewhere", &["a", "b"], CAUSE, "base"),
        "base" => ("catch", &["a"], CAUSE, "base"),
        _ => {
            let mode = name.strip_prefix("p-")?;
            let mode = MODES.iter().find(|known| **known == mode)?;
            (mode, &["a"], CAUSE, "base")
        }
    };
    Some(planted)
}

/// Every plant outside the default store, in a fixed order.
pub fn extras() -> Vec<String> {
    let mut names: Vec<String> = MODES.iter().map(|mode| format!("p-{mode}")).collect();
    for name in [
        "p-gapfirst",
        "p-gaplast",
        "p-nolockarchive",
        "p-slow",
        "p-catchbroken",
        "p-replayelsewhere",
        "base",
    ] {
        names.push(name.to_owned());
    }
    names
}

pub fn patch_of(mode: &str, before: &str) -> String {
    format!("--- a/mode\n+++ b/mode\n@@ -1 +1 @@\n-{before}\n+{mode}\n")
}

/// `json_text` is `text` as a JSON string.
pub fn json_text(text: &str) -> String {
    json::text(&Value::String(text.into()))
}

/// `write_plant` writes the plant `name` under `store`: its record, with each of `fields` replacing or
/// adding a member given as JSON text, and its patch, `patch` or the patch of `mode` over `before`.
pub fn write_plant(
    store: &Path,
    name: &str,
    (mode, expected, cause, before): Planted,
    fields: &[(&str, &str)],
    patch: Option<&str>,
) -> PathBuf {
    let place = store.join(name);
    fs::create_dir_all(&place).expect("the plant's directory is made");
    let expected: Vec<String> = expected.iter().map(|profile| json_text(profile)).collect();
    let mut members: Vec<(String, String)> = [
        ("id", json_text(name)),
        ("row", "1".to_owned()),
        ("fix", format!("{{\"commit\": \"{}\"}}", "0".repeat(40))),
        ("files", "[\"mode\"]".to_owned()),
        ("restores", "\"A defect.\"".to_owned()),
        ("proof", "\"a::test\"".to_owned()),
        ("expected", format!("[{}]", expected.join(", "))),
        ("miss_cause", cause.to_owned()),
    ]
    .map(|(key, value)| (key.to_owned(), value))
    .to_vec();
    for (key, value) in fields {
        match members.iter_mut().find(|(name, _)| name == key) {
            Some(member) => member.1 = (*value).to_owned(),
            None => members.push(((*key).to_owned(), (*value).to_owned())),
        }
    }
    let joined: Vec<String> = members
        .iter()
        .map(|(key, value)| format!("\"{key}\": {value}"))
        .collect();
    write(
        &place.join("plant.json"),
        format!("{{{}}}", joined.join(", ")),
    );
    write(
        &place.join("plant.patch"),
        patch.map_or_else(|| patch_of(mode, before), str::to_owned),
    );
    place
}

/// One finished run of the tool: its exit and both streams.
#[derive(Debug)]
pub struct Done {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

/// `record_in` is the JSON object of `artifact.json` in the run directory `run`, read whole; a record
/// that cannot be read or holds no object fails the caller with its path.
pub fn record_in(run: &Path) -> Object {
    let path = run.join("artifact.json");
    let bytes = fs::read(&path)
        .unwrap_or_else(|error| panic!("the rerun left no readable {}: {error}", path.display()));
    record_of(&path, &bytes)
}

/// `record_of` is the JSON object that `bytes`, read from `path`, hold as UTF-8 text; bytes outside
/// UTF-8, or a text that holds no JSON object, fail the caller with the path.
pub fn record_of(path: &Path, bytes: &[u8]) -> Object {
    let text = std::str::from_utf8(bytes)
        .unwrap_or_else(|error| panic!("{} holds no UTF-8 text: {error}", path.display()));
    let Ok(Value::Object(record)) = json::parse(text) else {
        panic!("{} holds no JSON object: {text}", path.display());
    };
    record
}

/// `rerun_record` is the record of the rerun whose proof log line is `line`: the JSON object of
/// `artifact.json` in the run's directory, the line's last member. It fails the caller where that
/// directory lies under no `proof/artifacts/<label>/`, or where it holds no readable record.
pub fn rerun_record(line: &[Value]) -> Object {
    let Some(Value::String(run)) = line.last() else {
        panic!("a proof log line ends with its run's directory: {line:?}");
    };
    let run = PathBuf::from(run.to_string());
    let kept = run.parent().expect("a run's directory has a parent");
    let place = kept.parent().expect("a rerun's directory has a parent");
    assert!(
        place.ends_with("proof/artifacts"),
        "the run {} lies under no proof/artifacts/<label>/",
        run.display()
    );
    record_in(&run)
}

/// One repository, plant store and pair of stand-ins a case; the scratch directory goes on drop.
pub struct Fixture {
    pub scratch: PathBuf,
    pub repo: PathBuf,
    pub store: PathBuf,
    pub score: PathBuf,
    pub work: PathBuf,
    pub log: PathBuf,
    pub proofs: PathBuf,
    pub hooked: PathBuf,
    pub stand_in: PathBuf,
    pub bin: PathBuf,
    pub head: String,
    pub env: Vec<(OsString, OsString)>,
}

impl Fixture {
    /// `new` builds the repository with the default store committed.
    pub fn new() -> Self {
        let base = crate::scratch_support::scratch_root();
        let scratch = super::repository::claimed(base, "run")
            .canonicalize()
            .expect("the scratch directory resolves");
        let (repo, standins) = (scratch.join("repo"), scratch.join("standins"));
        for directory in [&repo, &standins] {
            fs::create_dir(directory).expect("a fixture directory is made");
        }
        write(&scratch.join("gitconfig"), "");
        let mut path = standins.clone().into_os_string();
        path.push(":");
        path.push(super::repository::host_path());
        let mut env: Vec<(OsString, OsString)> = std::env::vars_os()
            .filter(|(name, _)| {
                let name = name.to_string_lossy();
                !name.starts_with("GIT_")
                    && ![
                        "PATH",
                        "RUSTC",
                        "GITHUB_RUN_ID",
                        "GITHUB_RUN_ATTEMPT",
                        "CARGO_PROFILE_DEV_OPT_LEVEL",
                    ]
                    .contains(&&*name)
                    && name != super::standins::ROLE
                    && name != super::standins::STARTS
            })
            .collect();
        for (name, value) in [
            ("GIT_CONFIG_NOSYSTEM", OsString::from("1")),
            (
                "GIT_CONFIG_GLOBAL",
                scratch.join("gitconfig").into_os_string(),
            ),
            ("GIT_CEILING_DIRECTORIES", scratch.clone().into_os_string()),
            ("GIT_AUTHOR_NAME", OsString::from("fixture")),
            ("GIT_AUTHOR_EMAIL", OsString::from("fixture@invalid")),
            ("GIT_COMMITTER_NAME", OsString::from("fixture")),
            ("GIT_COMMITTER_EMAIL", OsString::from("fixture@invalid")),
            ("PATH", path),
        ] {
            env.push((OsString::from(name), value));
        }
        executable(&standins.join("cargo"), &wrapper("cargo", &standins));
        executable(
            &standins.join(super::standins::TEST_EXECUTABLE),
            &wrapper("test", &standins),
        );
        executable(&standins.join("rustc"), RUSTC);
        let stand_in = scratch.join("campaign");
        executable(&stand_in, &wrapper("campaign", &standins));
        let store = repo.join("verification").join("plants");
        let mut fixture = Self {
            score: repo.join("target/plants/score.json"),
            work: scratch.join("work"),
            log: scratch.join("calls.jsonl"),
            proofs: scratch.join("proofs.jsonl"),
            hooked: scratch.join("hooked"),
            bin: scratch.join("bin"),
            store,
            stand_in,
            repo,
            scratch,
            head: String::new(),
            env,
        };
        fixture.git(&["init", "--quiet"]);
        write(&fixture.repo.join("mode"), "base\n");
        write(&fixture.repo.join(".gitignore"), "Cargo.lock\n");
        write(&fixture.repo.join("Cargo.lock"), CHECKOUT_LOCK);
        executable(
            &fixture.repo.join(".git/hooks/post-checkout"),
            &format!(
                "#!/bin/sh\necho \"$PWD\" >> '{}'\n",
                fixture.hooked.display()
            ),
        );
        write(&fixture.proofs, "");
        write(&fixture.log, "");
        for (name, planted) in PLANTS {
            write_plant(&fixture.store, name, planted, &[], None);
        }
        fixture.commit("fixture");
        fixture
    }

    /// `score_dir` returns the repository's `target/plants` directory.
    pub fn score_dir(&self) -> &Path {
        self.score.parent().expect("the score lies in a directory")
    }

    /// `git` runs Git in the repository with the fixture's environment and returns its output.
    pub fn git(&self, args: &[&str]) -> String {
        super::repository::git_in(&self.repo, &self.env, args)
    }

    /// `commit` commits every change and reads the new head.
    pub fn commit(&mut self, message: &str) {
        self.git(&["add", "--all"]);
        self.git(&["commit", "--quiet", "--no-gpg-sign", "--message", message]);
        self.head = self.git(&["rev-parse", "HEAD"]).trim().to_owned();
    }

    /// `stock` writes each named plant outside the default store that the store lacks and commits those
    /// plants alone, which moves the head.
    pub fn stock(&mut self, names: &[&str]) {
        let missing: Vec<&str> = names
            .iter()
            .copied()
            .filter(|name| extra(name).is_some() && !self.store.join(name).exists())
            .collect();
        if missing.is_empty() {
            return;
        }
        let mut paths = Vec::new();
        for name in &missing {
            let place = write_plant(
                &self.store,
                name,
                extra(name).expect("an extra plant"),
                &[],
                None,
            );
            paths.push(place.to_string_lossy().into_owned());
        }
        let mut add = vec!["add", "--"];
        add.extend(paths.iter().map(String::as_str));
        self.git(&add);
        let mut commit = vec![
            "commit",
            "--quiet",
            "--no-gpg-sign",
            "--message",
            "more plants",
            "--",
        ];
        commit.extend(paths.iter().map(String::as_str));
        self.git(&commit);
        self.head = self.git(&["rev-parse", "HEAD"]).trim().to_owned();
    }

    /// `args` are the tool's arguments for the plants `names`, stocked first: the stand-in `campaign`,
    /// the work directory, 2 workers, 1 s and 3 rounds a sweep, then `extra`.
    pub fn args(&mut self, names: &[&str], extra: &[&str], work: Option<&Path>) -> Vec<OsString> {
        self.stock(names);
        let work = work.unwrap_or(&self.work).as_os_str().to_os_string();
        let mut args: Vec<OsString> = vec![
            "--campaign".into(),
            self.stand_in.clone().into_os_string(),
            "--work".into(),
            work,
        ];
        args.extend(["--workers", "2", "--for", "1", "--rounds", "3"].map(OsString::from));
        args.extend(extra.iter().map(OsString::from));
        for name in names {
            args.extend([OsString::from("--plant"), OsString::from(name)]);
        }
        args
    }

    /// `environment` is the fixture's environment with the stand-ins' variables and `more`.
    pub fn environment(&self, more: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        let mut env = self.env.clone();
        let watch = self.work.join("proof");
        let set: Vec<(&str, &std::ffi::OsStr)> = vec![
            ("STANDIN_LOG", self.log.as_os_str()),
            ("STANDIN_PROOF_LOG", self.proofs.as_os_str()),
            ("STANDIN_WATCH", watch.as_os_str()),
        ];
        for (name, value) in set {
            env.push((name.into(), value.to_os_string()));
        }
        for (name, value) in more {
            env.retain(|(known, _)| known != name);
            env.push(((*name).into(), (*value).into()));
        }
        env
    }

    /// `command` is the tool started with `args` and `env` in `cwd`.
    pub fn command(&self, args: &[OsString], env: &[(OsString, OsString)], cwd: &Path) -> Command {
        let mut command = Command::new(BINARY);
        command
            .arg(&self.repo)
            .arg("plant-runner")
            .args(args)
            .current_dir(cwd)
            .env_clear()
            .envs(env.iter().cloned())
            .stdin(Stdio::null());
        defaults(&mut command);
        command
    }

    /// `run_with` runs the tool with `args` and `env` in `cwd`.
    pub fn run_with(&self, args: &[OsString], env: &[(OsString, OsString)], cwd: &Path) -> Done {
        let output = self
            .command(args, env, cwd)
            .output()
            .expect("the tool starts");
        self.no_stand_in_failed();
        Done {
            code: output.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }

    /// `run` runs the plants `names` from the repository with `env` added.
    pub fn run(&mut self, names: &[&str], env: &[(&str, &str)]) -> Done {
        self.run_in(names, &[], env, None)
    }

    /// `run_in` runs the plants `names` with `extra` arguments, `env` added and work directory `work`.
    pub fn run_in(
        &mut self,
        names: &[&str],
        extra: &[&str],
        env: &[(&str, &str)],
        work: Option<&Path>,
    ) -> Done {
        let args = self.args(names, extra, work);
        let env = self.environment(env);
        let repo = self.repo.clone();
        self.run_with(&args, &env, &repo)
    }

    /// `spawn` starts the tool on the plants `names`, after `prefix` when one is given, with both
    /// streams in files of the scratch directory; with `group` it leads a process group of its own.
    pub fn spawn(&mut self, names: &[&str], prefix: &[&str], group: bool) -> Runner {
        self.spawn_with(names, prefix, group, |_| {})
    }

    /// `spawn_with` is [`Fixture::spawn`] with `configure` applied to the command before it starts.
    pub fn spawn_with(
        &mut self,
        names: &[&str],
        prefix: &[&str],
        group: bool,
        configure: impl FnOnce(&mut Command),
    ) -> Runner {
        let args = self.args(names, &[], None);
        let env = self.environment(&[]);
        let mut command = Command::new(prefix.first().copied().unwrap_or(BINARY));
        if let Some(rest) = prefix.get(1..) {
            command.args(rest).arg(BINARY);
        }
        let (out, err) = (self.scratch.join("tool.out"), self.scratch.join("tool.err"));
        command
            .arg(&self.repo)
            .arg("plant-runner")
            .args(&args)
            .current_dir(&self.repo)
            .env_clear()
            .envs(env.iter().cloned())
            .stdin(Stdio::null())
            .stdout(fs::File::create(&out).expect("the output file is made"))
            .stderr(fs::File::create(&err).expect("the error file is made"));
        if group {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        defaults(&mut command);
        configure(&mut command);
        Runner {
            child: command.spawn().expect("the tool starts"),
            err,
        }
    }

    /// `no_stand_in_failed` fails the case when a stand-in panicked.
    pub fn no_stand_in_failed(&self) {
        let failed = self.scratch.join(super::standins::FAILED);
        if let Ok(text) = fs::read_to_string(&failed) {
            panic!("a stand-in failed: {text}");
        }
    }

    /// `sentence` is the score's sentence.
    pub fn sentence(&self) -> String {
        let (written, _) = self.results();
        text_of(written.get("sentence").expect("a sentence"))
    }

    /// `results` is the score and its plants by id.
    pub fn results(&self) -> (Object, BTreeMap<String, Object>) {
        let text = fs::read_to_string(&self.score)
            .unwrap_or_else(|error| panic!("no readable score: {error}"));
        let Ok(Value::Object(written)) = json::parse(&text) else {
            panic!("the score is no JSON object: {text}");
        };
        let mut plants = BTreeMap::new();
        if let Some(Value::Array(entries)) = written.get("plants") {
            for entry in entries {
                let Value::Object(entry) = entry else {
                    panic!("a plant is an object")
                };
                let Some(Value::String(id)) = entry.get("id") else {
                    panic!("a plant names its id")
                };
                plants.insert(id.to_string(), entry.clone());
            }
        }
        (written, plants)
    }

    fn lines_of(path: &Path) -> Vec<Vec<Value>> {
        let text =
            fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        text.lines()
            .map(|line| match json::parse(line) {
                Ok(Value::Array(items)) => items,
                other => panic!("{line}: {other:?}"),
            })
            .collect()
    }

    /// `calls` are the stand-in's calls whose arguments start with `prefix`.
    pub fn calls(&self, prefix: &[&str]) -> Vec<Vec<String>> {
        Self::lines_of(&self.log)
            .into_iter()
            .map(|items| {
                items
                    .iter()
                    .map(|item| match item {
                        Value::String(arg) => arg.to_string(),
                        other => panic!("{other:?}"),
                    })
                    .collect::<Vec<String>>()
            })
            .filter(|call| {
                call.len() >= prefix.len() && call.iter().zip(prefix).all(|(arg, want)| arg == want)
            })
            .collect()
    }

    /// `proof_log` are the lines the `cargo metadata` stand-in logged, one a rerun, in the order of the
    /// reruns: the tree's mode, the working directory, `CARGO_TARGET_DIR`, `CARGO_BUILD_BUILD_DIR`, the
    /// tree's `Cargo.lock` or null, whether the rerun's tool leads its own session, and the run's
    /// directory, whose record [`rerun_record`] reads.
    pub fn proof_log(&self) -> Vec<Vec<Value>> {
        Self::lines_of(&self.proofs)
    }

    /// `lines` are the lines of `self.scratch.join(name)`, or none where the read fails.
    pub fn lines(&self, name: &str) -> Vec<String> {
        fs::read_to_string(self.scratch.join(name))
            .map(|text| text.lines().map(str::to_owned).collect())
            .unwrap_or_default()
    }

    /// `proof_modes` are the modes of the proof log's records.
    pub fn proof_modes(&self) -> Vec<String> {
        self.proof_log()
            .iter()
            .map(|record| text_of(&record[0]))
            .collect()
    }

    /// `proof_tests` are the test ids of the proof log's records whose mode `keep` takes.
    pub fn proof_tests(&self, keep: impl Fn(&str) -> bool) -> Vec<String> {
        self.proof_log()
            .iter()
            .filter(|record| keep(&text_of(&record[0])))
            .map(|line| match rerun_record(line).get("test_id") {
                Some(Value::String(test)) => test.to_string(),
                other => panic!("the record names its test: {other:?}"),
            })
            .collect()
    }

    /// `rejected` asserts an exit 2 with `text` on standard error, no stand-in call, no work directory and
    /// no score.
    pub fn rejected(&self, done: &Done, text: &str) {
        assert_eq!(done.code, 2, "{}", done.stderr);
        assert!(done.stderr.contains(text), "{text:?} in {}", done.stderr);
        assert!(self.calls(&[]).is_empty());
        assert!(!self.work.exists());
        assert!(!self.score.exists());
    }

    /// `verdict` asserts the plant's result and a reason that holds `reason`, and returns its entry.
    pub fn verdict(&self, name: &str, result: &str, reason: &str) -> Object {
        let (_, plants) = self.results();
        let plant = plants
            .get(name)
            .unwrap_or_else(|| panic!("no plant {name}"))
            .clone();
        let found = text_of(plant.get("reason").expect("a reason"));
        assert_eq!(
            text_of(plant.get("result").expect("a result")),
            result,
            "{name}: {found}"
        );
        assert!(found.contains(reason), "{name}: {reason:?} in {found:?}");
        plant
    }

    /// `state` is what a run must leave as it was: the head, the status with ignored files, the
    /// worktrees, the refs, the stash, the local configuration, and the bytes of `mode`, the index, the
    /// checkout's `Cargo.lock`, the repository's configuration and its `post-checkout` hook.
    pub fn state(&self) -> Vec<Vec<u8>> {
        let mut state: Vec<Vec<u8>> = [
            &["rev-parse", "HEAD"][..],
            &[
                "status",
                "--porcelain",
                "--ignored",
                "--untracked-files=all",
            ],
            &["worktree", "list", "--porcelain"],
            &["for-each-ref"],
            &["stash", "list"],
            &["config", "--list", "--local"],
        ]
        .iter()
        .map(|args| self.git(args).into_bytes())
        .collect();
        for path in [
            "mode",
            ".git/index",
            "Cargo.lock",
            ".git/config",
            ".git/hooks/post-checkout",
        ] {
            state.push(fs::read(self.repo.join(path)).expect("a kept file reads"));
        }
        state
    }

    /// `git_shim` writes a `git` shim and returns `("PATH", value)`, where `value` puts the shim's
    /// directory first. The shim runs the shell text `action` once for each argument of a Git command
    /// that equals `word`, with the real Git as `$real`, and then starts the real Git with the
    /// command's arguments. An action that exits ends the shim with its status in the real Git's
    /// place.
    ///
    /// An action whose case signals the tool calls the shell function `pause_for_signal`, which sends
    /// nothing: it makes the file [`PAUSED`] of the scratch directory and returns once the file [`RESUME`]
    /// stands there. Where that takes more than 30 s it appends a line to the file
    /// [`super::standins::FAILED`] and ends the stand-in with status 1. The case answers the pause with
    /// [`Runner::signal_paused`].
    pub fn git_shim(&self, word: &str, action: &str) -> (&'static str, String) {
        fs::create_dir_all(&self.bin).expect("the shim's directory is made");
        let real = which("git", &self.path());
        let pause = format!(
            "pause_made={}\npause_until={}\npause_failed={}\n{PAUSE}",
            quoted(&self.scratch.join(PAUSED)),
            quoted(&self.scratch.join(RESUME)),
            quoted(&self.scratch.join(super::standins::FAILED))
        );
        executable(
            &self.bin.join("git"),
            &format!(
                "#!/bin/sh\nreal={real}\n{pause}for word in \"$@\"; do\n  if [ \"$word\" = {word} ]; then\n    \
                 {action}\n  fi\ndone\nexec \"$real\" \"$@\"\n"
            ),
        );
        ("PATH", format!("{}:{}", self.bin.display(), self.path()))
    }

    fn path(&self) -> String {
        self.env
            .iter()
            .find(|(name, _)| name == "PATH")
            .map(|(_, value)| value.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = Command::new("chmod")
            .args(["-R", "u+rwx"])
            .arg(&self.scratch)
            .status();
        let _ = fs::remove_dir_all(&self.scratch);
    }
}

/// `which` finds `program` on `path`.
pub fn which(program: &str, path: &str) -> String {
    path.split(':')
        .map(|entry| Path::new(entry).join(program))
        .find(|candidate| candidate.is_file())
        .unwrap_or_else(|| panic!("no {program} on {path}"))
        .to_string_lossy()
        .into_owned()
}

/// `text_of` is a JSON string's text, or its JSON text otherwise.
pub fn text_of(value: &Value) -> String {
    match value {
        Value::String(text) => text.to_string(),
        other => json::text(other),
    }
}

/// `object` is `value` as a JSON object's JSON text, for a comparison with an expected text.
pub fn shown(value: Option<&Value>) -> String {
    value.map_or_else(|| "missing".to_owned(), json::text)
}

/// A tool started in the background, with its error output in a file.
pub struct Runner {
    pub child: Child,
    err: PathBuf,
}

impl Runner {
    /// `signal` sends `signal` to the tool, or to its process group with `group`.
    pub fn signal(&self, signal: i32, group: bool) {
        let pid = libc::pid_t::try_from(self.child.id()).expect("a pid fits");
        // SAFETY: `kill` and `killpg` take integers and touch no memory of the caller.
        let sent = unsafe {
            if group {
                libc::killpg(pid, signal)
            } else {
                libc::kill(pid, signal)
            }
        };
        assert_eq!(sent, 0, "the signal is sent");
    }

    /// `signal_paused` waits at most 30 s for a stand-in of the fixture to pause, sends `signal` to the
    /// tool, and lets the stand-in go on. The runner holds the tool as a child it has not reaped, so the
    /// tool's id names the tool at the send, whether it still runs or has ended.
    pub fn signal_paused(&mut self, signal: i32) {
        wait_for(&self.err.with_file_name(PAUSED), &mut self.child);
        self.signal(signal, false);
        fs::File::create_new(self.err.with_file_name(RESUME)).expect("the stand-in is let go on");
    }

    /// `finish` waits at most 60 s for the tool and returns its exit and error output.
    pub fn finish(&mut self) -> (i32, String) {
        let start = Instant::now();
        let status = loop {
            if let Some(status) = self.child.try_wait().expect("the wait succeeds") {
                break status;
            }
            if start.elapsed() > Duration::from_secs(60) {
                let _ = self.child.kill();
                let _ = self.child.wait();
                panic!("the tool ran past 60 s");
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let err = fs::read_to_string(&self.err).unwrap_or_default();
        if let Ok(text) = fs::read_to_string(self.err.with_file_name(super::standins::FAILED)) {
            panic!("a stand-in failed: {text}");
        }
        (status.code().unwrap_or(-1), err)
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        end(&mut self.child);
    }
}

/// `wait_for` waits at most 30 s for `path` and fails the caller with the text [`waited`] returns.
pub fn wait_for(path: &Path, child: &mut Child) {
    if let Err(missing) = waited(path, child) {
        panic!("{missing}");
    }
}

/// `waited` waits at most 30 s for `path`. It returns the failure's text once 30 s pass, or once
/// `child` has exited and `path` still does not stand; a `path` made before `child` exits counts.
pub fn waited(path: &Path, child: &mut Child) -> Result<(), String> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(30) {
        if path.exists() {
            return Ok(());
        }
        if let Ok(Some(status)) = child.try_wait() {
            if path.exists() {
                return Ok(());
            }
            return Err(format!(
                "the tool exited {status} before {}",
                path.display()
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err(format!("no {} within 30 s", path.display()))
}

pub fn mode_bits(path: &Path) -> u32 {
    fs::metadata(path)
        .expect("the path stats")
        .permissions()
        .mode()
        & 0o777
}

pub fn defaults(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: the hook runs in the forked child before `exec` and calls only `signal`, which is
    // async-signal-safe.
    unsafe {
        command.pre_exec(|| {
            for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
                if libc::signal(signal, libc::SIG_DFL) == libc::SIG_ERR {
                    return Err(std::io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
}

/// `limit_file_size` makes the process `command` starts run with SIGXFSZ at its default action,
/// unblocked, and a soft file size limit of `bytes`, or of the hard limit where that is lower.
pub fn limit_file_size(command: &mut Command, bytes: u64) {
    use std::os::unix::process::CommandExt;
    // SAFETY: the hook runs in the forked child before `exec`. `signal`, `sigemptyset`, `sigaddset`
    // and `sigprocmask` are async-signal-safe; `getrlimit64` and `setrlimit64` are in glibc each one
    // system call that takes no lock and allocates nothing. The hook writes only locals that it
    // initializes first.
    unsafe {
        command.pre_exec(move || {
            libc::signal(libc::SIGXFSZ, libc::SIG_DFL);
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::sigaddset(&mut set, libc::SIGXFSZ);
            libc::sigprocmask(libc::SIG_UNBLOCK, &set, std::ptr::null_mut());
            let mut limit: libc::rlimit64 = std::mem::zeroed();
            if libc::getrlimit64(libc::RLIMIT_FSIZE, &mut limit) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            limit.rlim_cur = bytes.min(limit.rlim_max);
            if libc::setrlimit64(libc::RLIMIT_FSIZE, &limit) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}
