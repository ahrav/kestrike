use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::check::{BROKEN, NO_VERDICT, Run, STOP, UNWRITTEN, checked, unanswered, unconfirmed};
use super::lock::packages;
use super::table::{CELL, IO2_ROW, Install, Lock, ROWS, Row};
use crate::environ::{Environ, set};
use crate::ownership::foreign_toolchain_paths;
use crate::paths::tests::{Scratch, names_in};
use crate::process::{INTERRUPT, Interrupt, install_handlers};
use crate::python::hexdigest;
use crate::restart::{Start, case_id, exempt, started_again};
use crate::stand_in::executable as installed;
use crate::temp_dir::make_temp_dir;
use crate::tools::baseline_executor::environment::children;
use crate::tools::baseline_executor::overlay::{IO2, IO2_PACKAGE, Overlay, Patch, laid};
use crate::tools::pre_push_checks::{scratch_refusal, unsignalled};

const TESTS: &str = "mod first;\nmod last;\n";
const VOLUME: &str = "one\ntwo\n";
const PATCHED: &str = "one\nbetween\ntwo\n";
const PATCH: &str =
    "--- a/src/volume.rs\n+++ b/src/volume.rs\n@@ -1,2 +1,3 @@\n one\n+between\n two\n";
const START_FORM: &str = "the form for the start commit\n";
const MODULE: [(&str, &str); 6] = [
    ("golden/tape.txt", "a golden file laid beside the module\n"),
    ("src/kind/deep/part.rs", "a file below a directory\n"),
    ("src/kind/form.rs", "the form for this tree\n"),
    ("src/kind/form.start.rs", START_FORM),
    ("src/kind/measure.rs", "the measure case\n"),
    ("src/kind/volume.patch", PATCH),
];
const LAID: [&str; 2] = ["src/kind", "golden/tape.txt"];
const LIMIT: &str = "30m";

/// What the line of a fixture's row that compiles says behind its start commit: the build read
/// the four source files the row lays, and the row states none as unread.
const READ: &str = ": the build read 4 laid source files, and the row states 0 as unread";

/// A commit id that no scratch checkout holds.
const ABSENT: &str = "1234567890123456789012345678901234567890";

/// The stand-in for the build's supervisor: it records its words and starts the command behind
/// the tool's four words. Where its `.exit` file stands, it runs the command to its end and then
/// exits with the code that file states, as a supervisor that stopped the build at its limit.
const SUPERVISOR: &str = "#!/bin/sh\n\
    printf '%s\\n' \"$*\" >> \"$0.args\"\n\
    shift 4\n\
    if [ -f \"$0.exit\" ]; then \"$@\"; exit \"$(cat \"$0.exit\")\"; fi\n\
    exec \"$@\"\n";

/// The stand-in for Cargo: it records its words, its working directory and the three places the
/// tool names for Cargo, and runs the plan of the package it is asked for, or the plan `metadata`
/// for that command. A start that reads the configuration or the host, by its first word, is
/// recorded in `cargo.probes` alone, with its working directory, and answered by the plan `config`
/// or `host`, or with an empty table and the line `host: first-host-linux`.
///
/// A check of a package with no plan gives the good answer of a build, the function `good`, which
/// a plan calls for the same answer. It is three functions of the stand-in in their order, and a
/// plan calls one of them alone for a part of it. `record` writes the dependency file of the
/// unit that the variable `unit` names, beside that `.rmeta` file and under its name without
/// `lib` and without its ending, with a rule for that file and one for each file of its words;
/// `artifact` prints
/// the unit's artifact line for the library root, the test profile's mark and the debug
/// assertions of its three words; and `closing` prints the closing line of a build that
/// succeeded. The good answer names the library root `src/lib.rs` of the working directory and
/// each laid source file of the fixture's rows, at the test profile, with the debug assertions
/// that the last word of the start asked for.
///
/// The stand-in writes three things. The two passes name two files:
/// the unit's `.rmeta` file and its record hold one hash for the pass whose last word asks for
/// the debug assertions and another for the pass that asks for none. `record` writes a file's
/// name with each blank behind a backslash and leaves the output's name as it is. And
/// `artifact` prints the library root and the unit's `.rmeta` file as JSON strings, with each
/// backslash and each double quote behind a backslash and each control character but a line
/// feed as `\u00XX`.
///
/// A check that finds an item `compile_error!` in the exchanged form of the fixture's rows,
/// `src/kind/form.rs` of the working directory, is a control build. It is answered by the plan
/// `control` where one stands, and else by the function `refused`, as a compiler answers that
/// file: the error of the `compile_error!` item that stands under the attribute of the debug
/// assertions the start asked for, with the item's own text as its message and its own line in
/// the exchanged form as its primary place, under the library root `src/lib.rs` of the working
/// directory as its target's root, or under the path of the variable `root` where a plan sets
/// one, then the closing line of a build that failed, and
/// exit 101. `refused` with a word, `true` or `false`, answers for that mode in the place of the
/// one that was asked. The stand-in reads both from the file and holds no text of the tool's.
const CARGO: &str = "#!/bin/sh\n\
    case \"$1\" in -Zunstable-options|-vV)\n\
    printf '%s: %s\\n' \"$(pwd)\" \"$*\" >> \"$0.probes\"\n\
    plan=config; answer='{}'\n\
    [ \"$1\" = -vV ] && plan=host && answer='host: first-host-linux'\n\
    [ -f \"$0.$plan\" ] || { printf '%s\\n' \"$answer\"; exit 0; }\n\
    . \"$0.$plan\"; exit;;\n\
    esac\n\
    printf '%s\\n' \"$*\" >> \"$0.args\"\n\
    pwd >> \"$0.cwd\"\n\
    printf '%s\\n' \"$CARGO_TARGET_DIR\" \"$CARGO_BUILD_BUILD_DIR\" \"$CARGO_RESOLVER_LOCKFILE_PATH\" \
    >> \"$0.places\"\n\
    word=$1; plan=$1\n\
    while [ $# -gt 0 ]; do [ \"$1\" = -p ] && plan=$2; asked=${1##*=}; shift; done\n\
    hash=0123456789abcdef; [ \"$asked\" = false ] && hash=fedcba9876543210\n\
    unit=$CARGO_TARGET_DIR/debug/deps/lib$plan-$hash.rmeta\n\
    record() {\n\
    mkdir -p \"${unit%/*}\"\n\
    name=${unit##*/}; name=${name#lib}\n\
    files=$(printf '%s\\n' \"$@\" | sed 's/ /\\\\ /g')\n\
    { printf '%s: %s\\n\\n' \"$unit\" \"$(printf '%s' \"$files\" | tr '\\n' ' ')\"\n\
    printf '%s\\n' \"$files\" | sed 's/$/:/'; } > \"${unit%/*}/${name%.*}.d\"\n\
    }\n\
    controls=$(n=1; while [ $n -lt 32 ]; do [ $n -eq 10 ] || \
    printf 's/\\\\x%02x/\\\\\\\\u%04x/g;' $n $n; n=$((n + 1)); done)\n\
    string() { printf '%s' \"$1\" | \
    sed -e 's/\\\\/\\\\\\\\/g; s/\"/\\\\\"/g' -e \"$controls\"; }\n\
    artifact() {\n\
    printf '{\"reason\":\"compiler-artifact\",\"target\":{\"src_path\":\"%s\"},' \
    \"$(string \"$1\")\"\n\
    printf '\"profile\":{\"debug_assertions\":%s,\"test\":%s},' \"$3\" \"$2\"\n\
    printf '\"filenames\":[\"%s\"]}\\n' \"$(string \"$unit\")\"\n\
    }\n\
    closing() { printf '%s\\n' '{\"reason\":\"build-finished\",\"success\":true}'; }\n\
    good() {\n\
    record src/lib.rs src/kind/deep/part.rs src/kind/form.rs src/kind/form.start.rs \
    src/kind/measure.rs\n\
    artifact \"$(pwd)/src/lib.rs\" true \"$asked\"\n\
    closing\n\
    }\n\
    form=src/kind/form.rs\n\
    refused() {\n\
    mode=${1:-$asked}\n\
    attribute='#[cfg(debug_assertions)]'\n\
    [ \"$mode\" = false ] && attribute='#[cfg(not(debug_assertions))]'\n\
    found=$(awk -v attribute=\"$attribute\" \
    'held && /^compile_error!/ { print NR \":\" $0 } { held = ($0 == attribute) }' \"$form\")\n\
    text=$(printf '%s' \"$found\" | sed 's/^[0-9]*:compile_error!(\"\\(.*\\)\");$/\\1/')\n\
    printf '{\"reason\":\"compiler-message\",\"target\":{\"src_path\":\"%s\"},\
    \"message\":{\"message\":\"%s\",\"code\":null,\
    \"level\":\"error\",\"spans\":[{\"file_name\":\"%s\",\"line_start\":%s,\"is_primary\":true,\
    \"expansion\":null}]}}\\n' \"$(string \"${root:-$(pwd)/src/lib.rs}\")\" \"$text\" \"$form\" \
    \"${found%%:*}\"\n\
    printf '%s\\n' '{\"reason\":\"build-finished\",\"success\":false}'\n\
    exit 101\n\
    }\n\
    if [ \"$word\" = check ] && grep -q '^compile_error!' \"$form\" 2>/dev/null; then\n\
    [ -f \"$0.control\" ] || refused\n\
    . \"$0.control\"; exit\n\
    fi\n\
    [ -f \"$0.$plan\" ] || { [ \"$word\" != check ] || good; exit 0; }\n\
    . \"$0.$plan\"\n";

fn leaked(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

/// The four starts of Cargo for the build of `package`, as the stand-in records them: the pass
/// with the test profile's debug assertions on and its control build, which is the same start,
/// and then the pass with them off and its control build.
fn pair(package: &str) -> String {
    let check = format!(
        "check --locked -p {package} --lib --profile test --message-format=json --config \
         profile.test.debug-assertions="
    );
    format!("{check}true\n{check}true\n{check}false\n{check}false\n")
}

fn host_git() -> PathBuf {
    let path = std::env::var_os("PATH").expect("the test process has a PATH");
    std::env::split_paths(&path)
        .map(|entry| entry.join("git"))
        .find(|git| {
            fs::metadata(git)
                .is_ok_and(|status| status.is_file() && status.permissions().mode() & 0o111 != 0)
        })
        .expect("the host's PATH holds git")
}

/// The fixture's root: a directory of mode 0700 beside the test executable, in the build's own
/// directory, removed with what it holds when it is dropped. It stands there, and not under the
/// shared temporary directory, because the tool refuses a scratch directory below a directory
/// that others can write.
struct Root(PathBuf);

impl Drop for Root {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A scratch checkout of two commits. The first is the start commit: the file of test modules, a
/// file a patch changes, and nothing at a laid path. The second, `head`, holds the module with
/// both forms and its patch, a golden file beside it, and the module's line.
struct Fixture {
    _root: Option<Root>,
    root: PathBuf,
    top: PathBuf,
    tmp: PathBuf,
    caller: Environ,
    start: &'static str,
}

impl Fixture {
    /// The fixture's paths and its caller's environment over `root`: the stand-ins' directory
    /// ahead of Git's on `PATH`, and a `HOME` and a `TMPDIR` inside `root`.
    fn over(root: PathBuf) -> Self {
        let [top, bin, home, tmp] = ["top", "bin", "home", "tmp"].map(|name| root.join(name));
        let mut path = OsString::from(&bin);
        path.push(":");
        path.push(host_git().parent().expect("git has a directory"));
        path.push(":/usr/bin:/bin");
        let caller: Environ = vec![
            ("PATH".into(), path),
            ("HOME".into(), home.into()),
            ("TMPDIR".into(), tmp.clone().into()),
        ];
        let start = fs::read_to_string(root.join("start")).unwrap_or_default();
        Self {
            _root: None,
            root,
            top,
            tmp,
            caller,
            start: leaked(start),
        }
    }

    /// `rooted` makes the fixture's root with its four directories and, in `top`, a repository with
    /// no commit.
    fn rooted() -> Self {
        let beside = std::env::current_exe().expect("the test executable's path");
        let beside = beside.parent().expect("the executable's directory");
        let made = make_temp_dir("start-form-overlays-", beside).expect("a directory beside it");
        let root = fs::canonicalize(&made).expect("the fixture's root resolves");
        let made = Root(made);
        for name in ["top", "bin", "home", "tmp"] {
            let directory = root.join(name);
            fs::create_dir(&directory).expect("a directory of the fixture is made");
            // A umask of 002 leaves a new directory writable by its group, and the tool refuses
            // a scratch directory of that mode.
            fs::set_permissions(&directory, fs::Permissions::from_mode(0o700))
                .expect("the directory's mode is set");
        }
        let mut fixture = Self::over(root);
        fixture._root = Some(made);
        fixture.git(&["init", "--quiet", "--template=", "--initial-branch=main"]);
        fixture
    }

    fn new() -> Self {
        let mut fixture = Self::rooted();
        fixture.write("src/tests.rs", TESTS);
        fixture.write("src/volume.rs", VOLUME);
        fixture.write("src/cell.rs", "the start commit's cell\n");
        fixture.start = leaked(fixture.committed());
        fs::write(fixture.root.join("start"), fixture.start).unwrap();
        fixture.write("src/tests.rs", "mod first;\nmod kind;\nmod last;\n");
        for (path, text) in MODULE {
            fixture.write(path, text);
        }
        fixture.write("Cargo.lock", LOCK);
        fixture.write("native/digest.sh", "#!/bin/sh\n");
        fixture.write("native/beside.txt", "a file beside the digest script\n");
        fixture.committed();
        installed(&fixture.root.join("bin/tools"), SUPERVISOR);
        installed(&fixture.root.join("bin/cargo"), CARGO);
        fixture
    }

    /// `admitted` is [`Fixture::new`] where the tool's two rules of a scratch directory admit the
    /// fixture's ([`Fixture::admit`]).
    fn admitted() -> Option<Self> {
        Self::new().admit()
    }

    /// `compiled_by_cargo` is a fixture whose row a real Cargo builds, where the
    /// tool's rules admit its scratch directory ([`Fixture::admit`]): the package `one`, with no
    /// dependency and a lock of its own, whose library root is `lib` at the start commit and
    /// whose module `src/kind` is laid, with `module` as its root file and `start_form` as the
    /// form for the start commit. The
    /// tool's supervisor is the stand-in. The directory of the program that the variable `CARGO`
    /// names stands ahead on the fixture's `PATH`, and the tool starts `cargo` by name, so the
    /// search path gives the build the `cargo` of that directory where one stands there, and a
    /// compiler likewise: the tool gives a child no other variable
    /// of the toolchain. Where the run gives the case no `CARGO`, as a start of the test
    /// executable by hand, the program is the Cargo that built the case. The Cargo home under
    /// the fixture's home keeps Cargo off the network,
    /// since the tool's words for a build hold no `--offline`. `config` is the Cargo
    /// configuration of the start commit, `.cargo/config.toml` at its top, and none for an
    /// empty text: it stands in the start tree, below every other configuration file that
    /// Cargo reads for the build, so a setting it states is the one in effect whatever a file
    /// above the fixture says.
    fn compiled_by_cargo(lib: &str, [module, start_form]: [&str; 2], config: &str) -> Option<Self> {
        let built_by = || OsString::from(env!("CARGO"));
        let cargo = std::env::var_os("CARGO").unwrap_or_else(built_by);
        let mut fixture = Self::rooted();
        fixture.write("Cargo.toml", MANIFEST);
        fixture.write("Cargo.lock", MANIFEST_LOCK);
        fixture.write("src/lib.rs", lib);
        fixture.write("src/last.rs", "");
        if !config.is_empty() {
            fixture.write(".cargo/config.toml", config);
        }
        fixture.start = leaked(fixture.committed());
        fixture.write("src/kind/mod.rs", module);
        fixture.write("src/kind/form.rs", "pub fn call() {}\n");
        fixture.write("src/kind/form.start.rs", start_form);
        fixture.committed();
        installed(&fixture.root.join("bin/tools"), SUPERVISOR);
        let home = fixture.root.join("home/.cargo");
        fs::create_dir(&home).unwrap();
        fs::write(home.join("config.toml"), "[net]\noffline = true\n").unwrap();
        let mut path = OsString::from(Path::new(&cargo).parent().expect("Cargo has a directory"));
        path.push(":");
        path.push(crate::environ::get(&fixture.caller, "PATH").expect("the fixture has a PATH"));
        set(&mut fixture.caller, "PATH", path);
        fixture.admit()
    }

    /// `admit` returns the fixture where the tool's two rules of a scratch directory admit the
    /// fixture's, and `None` where they refuse it for a directory above the test executable, as
    /// on a host whose build directory stands below a directory that others can write. A case
    /// then holds what such a host leaves it, the one line ahead of every row, exit 3 and no
    /// build, and does not run its body: it prints one line that opens with `skipped:` and names
    /// the premise, and it fails where `KESTRIKE_REQUIRE_BODY` requires the body.
    fn admit(self) -> Option<Self> {
        let fixture = self;
        let refused = {
            let _unsignalled = unsignalled();
            scratch_refusal(Some(fixture.tmp.clone().into()), "run").is_some()
                || !foreign_toolchain_paths(&fixture.tmp)
                    .expect("the scratch directory's lineage reads")
                    .is_empty()
        };
        if !refused {
            return Some(fixture);
        }
        let (exit, out, _) = fixture.run(&[fixture.row("one")]);
        assert_eq!(exit, NO_VERDICT, "{out}");
        assert!(
            out.starts_with("start-form-overlays: no verdict: "),
            "{out}"
        );
        assert_eq!(fixture.recorded("cargo.args"), "", "no build starts");
        let premise = format!(
            "the tool refuses a scratch directory beside the test executable, {}: {}",
            fixture.tmp.display(),
            out.trim_end()
        );
        assert!(
            std::env::var_os("KESTRIKE_REQUIRE_BODY").is_none(),
            "not run where KESTRIKE_REQUIRE_BODY requires the case's body: {premise}"
        );
        println!("skipped: {premise}");
        None
    }

    /// `git` runs Git in the checkout, in the environment the tool gives its children.
    fn git(&self, args: &[&str]) -> String {
        let ran = Command::new(host_git())
            .arg("-C")
            .arg(&self.top)
            .args([
                "-c",
                "user.name=case",
                "-c",
                "user.email=case@example.invalid",
            ])
            .args(args)
            .env_clear()
            .envs(children(&self.caller))
            .output()
            .expect("git starts");
        let said = String::from_utf8_lossy(&ran.stderr);
        assert!(ran.status.success(), "git {args:?}: {said}");
        String::from_utf8(ran.stdout).expect("git prints text")
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.top.join(path);
        fs::create_dir_all(path.parent().expect("a file has a directory")).unwrap();
        fs::write(path, text).unwrap();
    }

    /// `committed` commits every change of the checkout and returns the commit's id.
    fn committed(&self) -> String {
        self.git(&["add", "--all"]);
        self.git(&["commit", "--quiet", "--message", "a commit of the fixture"]);
        self.git(&["rev-parse", "HEAD"]).trim_end().to_owned()
    }

    /// A row of the fixture named `name`, whose package has the same name: the module and the
    /// golden file laid, the module's line ahead of `mod last;`, and the one patch.
    fn row(&self, name: &'static str) -> Row<'static> {
        let patch = Patch {
            path: "src/kind/volume.patch",
            sha256: leaked(hexdigest(PATCH.as_bytes())),
            file: "src/volume.rs",
            patched: leaked(hexdigest(PATCHED.as_bytes())),
        };
        Row {
            name,
            overlay: Overlay {
                start: self.start,
                laid: &LAID,
                form: ["form.rs", "form.start.rs"],
                tests: "src/tests.rs",
                beside: "mod last;",
                added: "mod kind;",
                ahead: true,
                patches: Box::leak(Box::new([patch])),
            },
            package: name,
            root: "src/lib.rs",
            unread: &[],
            lock: Lock::Tracked,
            install: None,
        }
    }

    /// The row of a fixture that Cargo builds ([`Fixture::compiled_by_cargo`]): the module
    /// `src/kind` laid, with its line ahead of `mod last;` in the library root, and no patch.
    /// The start form lies in the start tree under its own name as well, where no `mod` line
    /// names it, and the row states it as read by no build.
    fn cargo_row(&self) -> Row<'static> {
        Row {
            name: "one",
            overlay: Overlay {
                start: self.start,
                laid: &["src/kind"],
                form: ["form.rs", "form.start.rs"],
                tests: "src/lib.rs",
                beside: "mod last;",
                added: "mod kind;",
                ahead: true,
                patches: &[],
            },
            package: "one",
            root: "src/lib.rs",
            unread: &["src/kind/form.start.rs"],
            lock: Lock::Tracked,
            install: None,
        }
    }

    /// `run` runs the tool's core over `rows` and returns its exit with what it wrote on standard
    /// output and on standard error.
    fn run(&self, rows: &[Row<'_>]) -> (u8, String, String) {
        self.run_in(rows, &self.caller, &Interrupt::new())
    }

    /// `run_in` is [`Fixture::run`] for a caller's environment and a record of signals.
    fn run_in(
        &self,
        rows: &[Row<'_>],
        caller: &Environ,
        interrupt: &Interrupt,
    ) -> (u8, String, String) {
        let mut out = Vec::new();
        let (exit, said) = self.run_into(rows, caller, interrupt, &mut out);
        let out = String::from_utf8(out).expect("the tool writes text");
        (exit, out, said)
    }

    /// `run_into` runs the tool's core with `out` as its standard output and returns its exit
    /// with what it wrote on standard error. It holds the guard of the pre-push cases that store
    /// a signal in the record the scratch rule reads.
    fn run_into(
        &self,
        rows: &[Row<'_>],
        caller: &Environ,
        interrupt: &Interrupt,
        out: &mut dyn Write,
    ) -> (u8, String) {
        let _unsignalled = unsignalled();
        self.run_held(rows, caller, interrupt, out)
    }

    /// `run_held` is [`Fixture::run_into`] for a caller that holds the suite's guard.
    fn run_held(
        &self,
        rows: &[Row<'_>],
        caller: &Environ,
        interrupt: &Interrupt,
        out: &mut dyn Write,
    ) -> (u8, String) {
        let image = self.root.join("bin/tools");
        let run = Run {
            rows,
            top: &self.top,
            caller,
            image: image.as_os_str(),
            limit: LIMIT,
            interrupt,
            stop: STOP,
        };
        let mut said = Vec::new();
        let exit = checked(&run, out, &mut said);
        (exit, String::from_utf8(said).expect("the tool writes text"))
    }

    /// The fixture's caller with `value` as its `TMPDIR`.
    fn caller_at(&self, value: &Path) -> Environ {
        let mut caller = self.caller.clone();
        set(&mut caller, "TMPDIR", value.into());
        caller
    }

    /// `run_signalled` runs the tool's core over `rows` and records SIGTERM in the run's record
    /// of signals once a stand-in has made the file `mark`, then makes the file `release`, which
    /// that stand-in waits for; it returns what [`Fixture::run`] returns. It takes the suite's
    /// guard first, so the minute it waits for `mark` starts behind the guard and not while
    /// another case holds it.
    fn run_signalled(&self, rows: &[Row<'_>], [mark, release]: [&Path; 2]) -> (u8, String, String) {
        let limit = std::time::Duration::from_secs(60);
        let interrupt = Interrupt::new();
        let _unsignalled = unsignalled();
        let mut out = Vec::new();
        let (exit, said) = std::thread::scope(|scope| {
            scope.spawn(|| {
                if stands_within(mark, limit) {
                    interrupt.record(libc::SIGTERM);
                }
                fs::write(release, "").unwrap();
            });
            self.run_held(rows, &self.caller, &interrupt, &mut out)
        });
        let out = String::from_utf8(out).expect("the tool writes text");
        (exit, out, said)
    }

    /// `waiting_git` puts the stand-in for a Git that waits ([`WAITING`]) ahead of the host's on
    /// the fixture's `PATH`, with the host's Git as the one it hands each call to and `at` as
    /// the call it waits at.
    fn waiting_git(&self, at: &str) {
        let bin = self.root.join("bin");
        installed(&bin.join("git"), WAITING);
        let host = host_git();
        fs::write(bin.join("git.host"), host.as_os_str().as_encoded_bytes()).unwrap();
        fs::write(bin.join("git.at"), at).unwrap();
    }

    /// `plan` gives the stand-in for Cargo the shell text it runs for `package`.
    fn plan(&self, package: &str, text: &str) {
        fs::write(self.root.join(format!("bin/cargo.{package}")), text).unwrap();
    }

    /// What a stand-in recorded beside itself under `name`, and the empty text where it recorded
    /// nothing.
    fn recorded(&self, name: &str) -> String {
        fs::read_to_string(self.root.join("bin").join(name)).unwrap_or_default()
    }

    /// The entries of the scratch directory and the count of the checkout's worktrees: a run that
    /// left nothing behind gives no entry and the one worktree of the checkout itself.
    fn left(&self) -> (Vec<String>, usize) {
        let listed = self.git(&["worktree", "list", "--porcelain"]);
        let trees = listed.lines().filter(|line| line.starts_with("worktree "));
        (names_in(&self.tmp), trees.count())
    }
}

const LOCK: &str = "version = 4\n\n[[package]]\nname = \"kept\"\nversion = \"1.0.0\"\n\
    source = \"registry+https://example.invalid/index\"\nchecksum = \"aa\"\n\n\
    [[package]]\nname = \"left-out\"\nversion = \"2.0.0\"\n";

/// The manifest of the package `one` that Cargo builds in a case: no dependency, and a workspace
/// of its own, since the fixture stands below the checkout's.
const MANIFEST: &str =
    "[package]\nname = \"one\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n";

/// The lock of [`MANIFEST`], as Cargo writes it.
const MANIFEST_LOCK: &str = "# This file is automatically @generated by Cargo.\n\
    # It is not intended for manual editing.\nversion = 4\n\n\
    [[package]]\nname = \"one\"\nversion = \"0.0.0\"\n";

/// One span of a compiler message, primary, at `file` and `line`, inside the macro expansion
/// `expansion`, a JSON value.
fn span((file, line): (&str, u64), expansion: &str) -> String {
    format!(
        "{{\"file_name\":\"{file}\",\"line_start\":{line},\"is_primary\":true,\
         \"expansion\":{expansion}}}"
    )
}

/// One compiler message of the build at `level`, as Cargo writes it on one line, with `code`, or
/// none for an empty one, and the spans `spans`, a JSON list's members.
fn message_of(level: &str, code: &str, said: &str, spans: &str) -> String {
    let code = match code {
        "" => "null".to_owned(),
        code => format!("{{\"code\":\"{code}\",\"explanation\":null}}"),
    };
    format!(
        "{{\"reason\":\"compiler-message\",\"package_id\":\"pkg\",\"message\":{{\"message\":\
         \"{said}\",\"code\":{code},\"level\":\"{level}\",\"spans\":[{spans}]}}}}"
    )
}

/// One error of the build: its primary span stands at `file` and `line`, inside a macro
/// expansion whose call site is `site` where one is given.
fn message(code: &str, said: &str, at: Option<(&str, u64)>, site: Option<(&str, u64)>) -> String {
    let expansion = site.map_or("null".to_owned(), |site| {
        format!(
            "{{\"span\":{},\"macro_decl_name\":\"m!\"}}",
            span(site, "null")
        )
    });
    let spans = at.map_or(String::new(), |at| span(at, &expansion));
    message_of("error", code, said, &spans)
}

/// The plan of a build that prints `messages` and fails as Cargo does behind a compiler error.
fn failing(messages: &[String]) -> String {
    format!(
        "cat <<'MESSAGES'\n{}\nMESSAGES\nexit 101\n",
        messages.join("\n")
    )
}

/// A row that compiles prints `ROW: compiles over START` with how many of its laid source files
/// the build read and how many the row states as unread, the run exits 0, and no directory and no
/// worktree is left. The build is two passes of `cargo check` over the package's library test
/// target at the test profile, with the debug assertions on and then off and with Cargo's JSON
/// messages, each under the supervisor and the limit and each followed by its control build,
/// the same start once more, in a start tree that
/// holds the overlay: the module's line ahead of the line the row names, the start form over the
/// exchanged file, the patched file and the file laid beside the module. The plan of the first
/// row keeps those files as its last build that is no control build finds them, the second
/// pass, so the exchanged file holds the start form's bytes again behind the first pass's
/// control build. Cargo starts with its
/// target directory, its build directory and its lock's path inside that tree. Each pass is read
/// as compiled on the good answer of the stand-in: the closing line of a build that succeeded,
/// the artifact line of the row's own unit with the debug assertions that pass asked for, and
/// the unit's record, which names each laid source file; and on the stand-in's answer to the
/// control build. A warning in a laid file, printed ahead of
/// that answer, changes nothing of a pass.
#[test]
fn each_row_that_compiles_prints_one_line_and_leaves_no_tree() {
    let Some(fixture) = Fixture::admitted() else {
        return;
    };
    let warned = message_of(
        "warning",
        "unused_variables",
        "unused variable",
        &span(("src/kind/measure.rs", 1), "null"),
    );
    let keeps = format!(
        "for file in src/tests.rs src/kind/form.rs src/volume.rs golden/tape.txt; do \
         cat \"$file\"; done > \"$0.tree\"\ncat <<'MESSAGES'\n{warned}\nMESSAGES\ngood\n"
    );
    fixture.plan("one", &keeps);
    let rows = [fixture.row("one"), fixture.row("two")];
    let start = fixture.start;
    let passed = format!("one: compiles over {start}{READ}\ntwo: compiles over {start}{READ}\n");
    assert_eq!(fixture.run(&rows), (0, passed, String::new()));
    assert_eq!(fixture.left(), (Vec::new(), 1), "nothing is left behind");
    let checks = format!("{}{}", pair("one"), pair("two"));
    assert_eq!(fixture.recorded("cargo.args"), checks);
    let supervised = fixture.recorded("tools.args");
    let top = fixture.top.display();
    let first = format!("{top} lane-supervise --drain {LIMIT} cargo check --locked -p one ");
    assert!(supervised.starts_with(&first), "{supervised}");
    let laid = format!(
        "mod first;\nmod kind;\nmod last;\n{START_FORM}{PATCHED}{}",
        MODULE[0].1
    );
    assert_eq!(fixture.recorded("cargo.tree"), laid);
    let cwd = fixture.recorded("cargo.cwd");
    let trees: Vec<&str> = cwd.lines().collect();
    let under = format!("{}/kestrike-start-form-", fixture.tmp.display());
    let rowed = |tree: &&str| tree.starts_with(&under) && tree.ends_with("/tree");
    let one = |trees: &[&str]| trees.iter().all(|tree| *tree == trees[0]);
    let twice = trees.len() == 8 && one(&trees[..4]) && one(&trees[4..]) && trees[0] != trees[4];
    assert!(twice && trees.iter().all(rowed), "{trees:?}");
    let places: String = trees
        .iter()
        .map(|tree| format!("{tree}/target\n{tree}/target\n{tree}/Cargo.lock\n"))
        .collect();
    assert_eq!(fixture.recorded("cargo.places"), places);
}

/// A row whose start commit the checkout lacks, as in a shallow clone, gets `no verdict` with the
/// commit named, and no build starts for it; the other row is judged, and the run exits 3. A check
/// that read a failed `git worktree add` as a pass or as a break fails here.
#[test]
fn a_row_whose_start_commit_the_checkout_lacks_gets_no_verdict_and_no_build() {
    let Some(fixture) = Fixture::admitted() else {
        return;
    };
    let mut shallow = fixture.row("one");
    shallow.overlay.start = ABSENT;
    let rows = [shallow, fixture.row("two")];
    let lines = format!(
        "one: no verdict: the start commit {ABSENT} is not in this checkout\n\
         two: compiles over {}{READ}\n",
        fixture.start
    );
    assert_eq!(fixture.run(&rows), (NO_VERDICT, lines, String::new()));
    let two = pair("two");
    assert_eq!(
        fixture.recorded("cargo.args"),
        two,
        "no build of the first row"
    );
    assert_eq!(fixture.left(), (Vec::new(), 1));
}

/// A build that fails otherwise than by an error in a laid file is no break: an error in a file
/// that is not laid, an error with no place, a build the supervisor ended at its limit, and a
/// build that fails with no compiler message each give `no verdict` with their cause and exit 3.
/// A build that the supervisor ended at its limit behind an error in a laid file prints that
/// error and the limit's line, and the error makes the row a break.
#[test]
fn a_build_that_fails_by_no_error_in_a_laid_file_gets_no_verdict_with_its_cause() {
    let Some(fixture) = Fixture::admitted() else {
        return;
    };
    let rows = [fixture.row("one")];
    let outside = message(
        "E0425",
        "cannot find value gone",
        Some(("src/cell.rs", 3)),
        None,
    );
    let unplaced = message("", "linking with cc failed", None, None);
    fixture.plan("one", &failing(&[outside, unplaced]));
    let lines = "one: no verdict: an error outside the laid files: src/cell.rs:3: error[E0425]: \
                 cannot find value gone\n\
                 one: no verdict: an error with no place: error: linking with cc failed\n";
    assert_eq!(
        fixture.run(&rows),
        (NO_VERDICT, lines.to_owned(), String::new())
    );

    fixture.plan(
        "one",
        "echo 'error: failed to run custom build command' >&2\nexit 101\n",
    );
    let unnamed = "one: no verdict: the build failed with no compiler error, Cargo's exit 101\n";
    let shown = "error: failed to run custom build command\n";
    assert_eq!(
        fixture.run(&rows),
        (NO_VERDICT, unnamed.to_owned(), shown.to_owned())
    );

    fs::write(fixture.root.join("bin/tools.exit"), "124").unwrap();
    let limit = format!("one: no verdict: the build passed its limit of {LIMIT}\n");
    assert_eq!(
        fixture.run(&rows),
        (NO_VERDICT, limit.clone(), String::new())
    );
    let laid = message(
        "E0599",
        "no method named ring",
        Some(("src/kind/measure.rs", 4)),
        None,
    );
    fixture.plan("one", &failing(&[laid]));
    let both = format!("one: src/kind/measure.rs:4: error[E0599]: no method named ring\n{limit}");
    assert_eq!(fixture.run(&rows), (BROKEN, both, String::new()));
    assert_eq!(fixture.left(), (Vec::new(), 1));
}

/// A row whose build's messages do not read gets `no verdict` with the messages' path and the
/// read's error, whatever the build's exit. Behind an error in a laid file, a check that took a
/// failed read for no message would name a build that failed with no compiler error; behind a
/// build that ended well it would name messages that hold no closing line; and at the
/// supervisor's limit the limit's line
/// still follows the read's. The stand-in for Cargo removes the file its standard output goes to,
/// and the expected path is the working directory it recorded.
#[test]
fn a_build_whose_messages_were_not_read_gets_no_verdict_whatever_its_exit() {
    let Some(fixture) = Fixture::admitted() else {
        return;
    };
    let rows = [fixture.row("one")];
    let unread = |plan: &str| {
        fixture.plan("one", &format!("rm ../messages.json\n{plan}"));
        let found = fixture.run(&rows);
        let cwd = fixture.recorded("cargo.cwd");
        let tree = cwd.lines().last().expect("the build started");
        let directory = tree
            .strip_suffix("/tree")
            .expect("it started in a start tree");
        let line = format!("one: no verdict: {directory}/messages.json: NotFound\n");
        (found, line)
    };
    let laid = message(
        "E0599",
        "no method named ring",
        Some(("src/kind/measure.rs", 4)),
        None,
    );
    let (found, line) = unread(&failing(&[laid]));
    assert_eq!(found, (NO_VERDICT, line, String::new()), "a failed build");
    let (found, line) = unread("");
    assert_eq!(found, (NO_VERDICT, line, String::new()), "a good build");
    fs::write(fixture.root.join("bin/tools.exit"), "124").unwrap();
    let (found, line) = unread("");
    let limit = format!("one: no verdict: the build passed its limit of {LIMIT}\n");
    assert_eq!(
        found,
        (NO_VERDICT, format!("{line}{limit}"), String::new()),
        "a build at its limit"
    );
    assert_eq!(fixture.left(), (Vec::new(), 1));
}

/// A row compiles where both of its passes do: the check with the test profile's debug
/// assertions on, and then, in the same start tree and target directory, with them off, as the
/// measured release build compiles. An error that the second pass alone gives, as a laid line
/// that names an item compiled under debug assertions alone, is the row's line at exit 1, where
/// one pass would print the row as compiling; an error of the first pass ends the row with no
/// second pass, so a single pass with the assertions off would miss it; and a row that passes
/// both prints one line. Each pass that compiles is followed by its control build, the same
/// start once more. The stand-in for Cargo reads the pass from the last word it was
/// started with. The row that passes both gets the same line once more under a scratch
/// directory whose name holds a tab, which then stands in the row's build directory and in both
/// paths of the artifact line: a stand-in that prints a path into its JSON line as it is
/// writes a line that does not read, and the row gets `no verdict`. Under that directory one
/// answer is turned down as well, a build that writes no record: the row's line names the
/// record below the directory, with the tab as the tool prints it, `\t`.
#[test]
fn a_row_compiles_where_both_of_its_passes_do() {
    let Some(fixture) = Fixture::admitted() else {
        return;
    };
    let rows = [fixture.row("one")];
    let check = "check --locked -p one --lib --profile test --message-format=json --config \
                 profile.test.debug-assertions=";
    let [on, off] = ["true", "false"].map(|value| format!("{check}{value}\n"));
    let unasserted = message(
        "E0425",
        "cannot find function refuse_next",
        Some(("src/kind/measure.rs", 4)),
        None,
    );
    // A build that fails with that error in the pass whose last word ends with `value`, and
    // gives the good answer in the other.
    let failing_at = |value: &str| {
        let _ = fs::remove_file(fixture.root.join("bin/cargo.args"));
        let plan = format!(
            "case \"$(tail -n 1 \"$0.args\")\" in *={value})\n{};;\n*) good;;\nesac\n",
            failing(std::slice::from_ref(&unasserted)).trim_end()
        );
        fixture.plan("one", &plan);
        fixture.run(&rows)
    };
    let line = "one: src/kind/measure.rs:4: error[E0425]: cannot find function refuse_next\n";
    let broken = (BROKEN, line.to_owned(), String::new());
    assert_eq!(failing_at("false"), broken, "an error of the second pass");
    assert_eq!(
        fixture.recorded("cargo.args"),
        format!("{on}{on}{off}"),
        "the second pass follows a first one that compiled, behind its control build"
    );
    assert_eq!(failing_at("true"), broken, "an error of the first pass");
    assert_eq!(
        fixture.recorded("cargo.args"),
        on,
        "no second pass behind a first one that failed"
    );
    fs::remove_file(fixture.root.join("bin/cargo.args")).unwrap();
    fixture.plan("one", "good\n");
    let passed = format!("one: compiles over {}{READ}\n", fixture.start);
    assert_eq!(fixture.run(&rows), (0, passed, String::new()), "both pass");
    assert_eq!(
        fixture.recorded("cargo.args"),
        format!("{on}{on}{off}{off}")
    );
    assert_eq!(fixture.left(), (Vec::new(), 1));

    let tabbed = fixture.root.join("a\ttab");
    fs::create_dir(&tabbed).unwrap();
    fs::set_permissions(&tabbed, fs::Permissions::from_mode(0o700)).unwrap();
    let found = fixture.run_in(&rows, &fixture.caller_at(&tabbed), &Interrupt::new());
    let same = format!("one: compiles over {}{READ}\n", fixture.start);
    assert_eq!(
        found,
        (0, same, String::new()),
        "a tab in the build directory's name"
    );
    let cwd = fixture.recorded("cargo.cwd");
    let tree = Path::new(cwd.lines().last().expect("the build started"));
    assert!(tree.starts_with(&tabbed), "{cwd:?}");
    assert_eq!(names_in(&tabbed), [""; 0], "nothing is left there");
    assert_eq!(fixture.left(), (Vec::new(), 1));

    fixture.plan(
        "one",
        "artifact \"$(pwd)/src/lib.rs\" true \"$asked\"\nclosing\n",
    );
    let found = fixture.run_in(&rows, &fixture.caller_at(&tabbed), &Interrupt::new());
    let cwd = fixture.recorded("cargo.cwd");
    let tree = cwd.lines().last().expect("the build started");
    assert!(Path::new(tree).starts_with(&tabbed), "{cwd:?}");
    let unrecorded = format!(
        "one: no verdict: {}/target/debug/deps/one-0123456789abcdef.d: NotFound\n",
        tree.replace('\t', "\\t")
    );
    assert_eq!(
        found,
        (NO_VERDICT, unrecorded, String::new()),
        "a build with no record under a tab in the build directory's name"
    );
    assert_eq!(names_in(&tabbed), [""; 0], "nothing is left there");
    assert_eq!(fixture.left(), (Vec::new(), 1));
}

/// A build that ends well and names no error is a pass only on what shows that it compiled the
/// row's unit: Cargo's one closing line, as the last message and with its success, the one
/// artifact line of the
/// library test target at the row's library root, with the debug assertions the pass asked for,
/// and the unit's record, which holds a rule for the `.rmeta` file that line names, below the
/// row's target directory, and names the exchanged file and each other laid source file.
/// Answers hold the tool to one line of the unit, to stated debug
/// assertions and to the `.rmeta` file the line names: a check that judges the first of two
/// artifact lines, one that takes a line with no stated assertions, by a `null` or by no such
/// member, for the ones it asked for,
/// and one that makes a record's name from another file of the line, or from the first of two
/// `.rmeta` files, each print `compiles over`
/// for its answer. The line that names a `.rlib` file alone has a whole record beside it whose
/// output rule is that file. A `.rmeta` file whose name does not open with `lib` has a whole
/// record too, under its own name, and gets words of its own.
///
/// Three answers hold the closing line. A closing line of a build that failed, alone, is none
/// of a build that succeeded. Behind a closing line that states success, a second one that
/// states failure, and the unit's artifact line, each give `no verdict`: a reader that takes
/// the first closing line prints `compiles over` for both.
///
/// Seven answers hold the record to the pass and the laid files to one set. A record whose one
/// output rule names another file, and one of per-file rules alone, are no record of the file
/// the line names: a check that reads whatever stands at the record's name prints `compiles
/// over` for both. An artifact line whose `.rmeta` file stands outside the row's target
/// directory, by a name that enters that directory and leaves it by `..`, with a whole record
/// beside it, passes a check that reads the record wherever the line puts it. A second pass
/// that names its own artifact and writes no record gets `no verdict` by that record's name,
/// while the first pass's record stands. A second pass that names the first pass's `.rmeta`
/// file, with the record that stands there, gets `no verdict` by that name, where a check that
/// does not compare the two names prints `compiles over`. A laid file that the build takes
/// away and that the
/// record does not name
/// is still one of the row's laid source files: a check that lists them behind the build
/// prints `compiles over` with a count of three. And a record that leaves out one laid file
/// that is not the exchanged one, with every file standing, gets `no verdict` by that file's
/// name: a check that counts each laid file off the row's list as read passes it.
///
/// Two answers pass. A record
/// that names laid source files behind `./` and by their whole paths passes. And two lines
/// beside the row's own change nothing: the artifact line of another unit, which names a
/// `.rmeta` file and a record of its own that names no laid file, and an artifact line that
/// states a target's name and nothing else, where a check that
/// counts every artifact line of the messages for its rule of one line gives `no verdict`, and
/// one that judges the first line reads the other unit's record. Each
/// expected path is below the working directory the stand-in recorded, and each answer is held
/// to its count of Cargo starts: one, or three where the first pass and its control build
/// stand ahead of a second pass that is turned down, and four for an answer that passes.
#[test]
fn a_build_that_ends_well_gets_no_verdict_without_what_shows_that_it_compiled() {
    let Some(fixture) = Fixture::admitted() else {
        return;
    };
    let rows = [fixture.row("one")];
    // The answers whose row did not get the one line of its cause behind its count of Cargo
    // starts, each with what the run gave.
    let differing = std::cell::RefCell::new(Vec::new());
    // A build whose stand-in runs `plan` gets the row's line of `cause` at exit 3, the value the
    // guide states and not the tool's constant, with the record's path for `RECORD` there and
    // the start tree's for `TREE`, behind `starts` starts of Cargo. The record's path goes in
    // as a text that opens with `TREE`, so the tree's own path goes in once and is scanned for
    // neither word.
    let answered = |plan: &str, cause: &str, context: &str, starts: usize| {
        let _ = fs::remove_file(fixture.root.join("bin/cargo.args"));
        fixture.plan("one", &format!("{plan}\n"));
        let found = fixture.run(&rows);
        let cwd = fixture.recorded("cargo.cwd");
        let tree = cwd.lines().last().expect("the build started");
        let record = "TREE/target/debug/deps/one-0123456789abcdef.d";
        let cause = cause.replace("RECORD", record).replace("TREE", tree);
        let line = format!("one: no verdict: {cause}\n");
        let started = fixture.recorded("cargo.args").lines().count();
        if found != (3, line, String::new()) || started != starts {
            let differs = format!("{context}: {started} starts of Cargo, {found:?}");
            differing.borrow_mut().push(differs);
        }
    };
    // An answer that the first pass is turned down for, and one that the second pass is turned
    // down for, behind a first pass and its control build.
    let lacks = |plan: &str, cause: &str, context: &str| answered(plan, cause, context, 1);
    let later = |plan: &str, cause: &str, context: &str| answered(plan, cause, context, 3);
    let named = "record src/lib.rs src/kind/deep/part.rs src/kind/form.rs \
                 src/kind/form.start.rs src/kind/measure.rs";
    let own = "artifact \"$(pwd)/src/lib.rs\" true \"$asked\"";
    let failed = "printf '%s\\n' '{\"reason\":\"build-finished\",\"success\":false}'";
    let unclosed = "Cargo's messages hold no closing line of a build that succeeded";
    let unnamed = "Cargo's messages name no artifact of the library test target at src/lib.rs";

    lacks(":", unclosed, "nothing printed");
    lacks("good | sed 's/}$//'", unclosed, "lines that do not parse");
    let other = "artifact \"$(pwd)/other/src/lib.rs\" true \"$asked\"";
    lacks(
        &format!("{named}; {other}; closing"),
        unnamed,
        "the artifact line of another package alone",
    );
    let untested = "artifact \"$(pwd)/src/lib.rs\" false \"$asked\"";
    lacks(
        &format!("{named}; {untested}; closing"),
        unnamed,
        "the library's artifact line outside the test profile",
    );
    lacks(&format!("{named}; {own}"), unclosed, "no closing line");
    lacks(
        &format!("{named}; {own}; {failed}"),
        unclosed,
        "a closing line of a build that failed, alone",
    );
    lacks(
        &format!("{named}; {own}; closing; {failed}"),
        "Cargo's messages hold 2 closing lines, and one build prints one",
        "a closing line that states success ahead of one that states failure",
    );
    lacks(
        &format!("{named}; closing; {own}"),
        "Cargo's closing line is not the last of its messages",
        "a closing line ahead of the unit's artifact line",
    );
    let unit = "the library test target at src/lib.rs";
    lacks(
        &format!("{named}; {own}; {own}; closing"),
        &format!("Cargo's messages name 2 artifacts of {unit}, and the tool judges one"),
        "two artifact lines of the unit",
    );
    let asserted =
        |had: &str| format!("{named}; artifact \"$(pwd)/src/lib.rs\" true {had}; closing");
    let differs = |asked: &str, had: &str| {
        format!(
            "the pass asked for debug assertions {asked}, and the build compiled {unit} with \
             them {had}"
        )
    };
    lacks(
        &asserted("false"),
        &differs("on", "off"),
        "a first pass without the debug assertions",
    );
    later(
        &asserted("true"),
        &differs("off", "on"),
        "a second pass with the debug assertions",
    );
    lacks(
        &asserted("null"),
        &differs("on", "unstated"),
        "an artifact line that states no debug assertions",
    );
    lacks(
        &format!("{named}; {own} | sed 's/\"debug_assertions\":[a-z]*,//'; closing"),
        &differs("on", "unstated"),
        "an artifact line with no member for the debug assertions",
    );
    let unfound =
        format!("the artifact of {unit} names no one .rmeta file, so its record is not found");
    lacks(
        &format!("unit=${{unit%.rmeta}}.rlib; {named}; {own}; closing"),
        &unfound,
        "an artifact line that names no .rmeta file",
    );
    lacks(
        &format!("{named}; {own} | sed 's|\"]}}$|\",\"/second/libone.rmeta\"]}}|'; closing"),
        &unfound,
        "an artifact line that names two .rmeta files",
    );
    lacks(
        &format!("unit=${{unit%/*}}/one-$hash.rmeta; {named}; {own}; closing"),
        &format!(
            "the artifact of {unit} names TREE/target/debug/deps/one-0123456789abcdef.rmeta, \
             whose name does not open with lib, so its record is not found"
        ),
        "an artifact line whose .rmeta file has no lib ahead of its name",
    );
    lacks(&format!("{own}; closing"), "RECORD: NotFound", "no record");
    lacks(
        "good; echo 'no rule' >> \"${unit%/*}/one-0123456789abcdef.d\"",
        "RECORD is no dependency file of one build: line 8 is no rule",
        "a record that does not read as one",
    );
    let unexchanged =
        "record src/lib.rs src/kind/deep/part.rs src/kind/form.start.rs src/kind/measure.rs";
    lacks(
        &format!("{unexchanged}; {own}; closing"),
        "the record RECORD does not name src/kind/form.rs, so the build of the library test \
         target at src/lib.rs did not read that laid file",
        "a record that does not name the exchanged file",
    );
    let unruled = "the record RECORD holds no rule for the output \
                   TREE/target/debug/deps/libone-0123456789abcdef.rmeta, so it does not show \
                   what the build of the library test target at src/lib.rs read";
    lacks(
        &format!(
            "held=$unit; unit=${{unit%/*}}/libother-$hash.rmeta; {named}; \
             mv \"${{unit%/*}}/other-$hash.d\" \"${{unit%/*}}/one-$hash.d\"; unit=$held; {own}; \
             closing"
        ),
        unruled,
        "a record whose output rule names another file",
    );
    lacks(
        &format!("{named}; sed -i '/: /d' \"${{unit%/*}}/one-$hash.d\"; {own}; closing"),
        unruled,
        "a record of per-file rules alone",
    );
    lacks(
        &format!(
            "unit=$CARGO_TARGET_DIR/../elsewhere/debug/deps/libone-$hash.rmeta; {named}; {own}; \
             closing"
        ),
        "the artifact of the library test target at src/lib.rs names \
         TREE/target/../elsewhere/debug/deps/libone-0123456789abcdef.rmeta, which is no \
         absolute path below the row's target directory TREE/target, so its record is not read",
        "an artifact line whose .rmeta file stands outside the target directory",
    );
    later(
        &format!("case $asked in true) good;; *) {own}; closing;; esac"),
        "TREE/target/debug/deps/one-fedcba9876543210.d: NotFound",
        "a second pass that writes no record of its own",
    );
    later(
        "hash=0123456789abcdef; unit=$CARGO_TARGET_DIR/debug/deps/lib$plan-$hash.rmeta; good",
        &format!(
            "both passes' artifacts of {unit} name \
             TREE/target/debug/deps/libone-0123456789abcdef.rmeta, so the record there is not \
             known as the second pass's own"
        ),
        "a second pass that names the first pass's .rmeta file",
    );
    lacks(
        &format!(
            "rm -f src/kind/measure.rs; record src/lib.rs src/kind/deep/part.rs \
             src/kind/form.rs src/kind/form.start.rs; {own}; closing"
        ),
        "the record RECORD does not name src/kind/measure.rs, so the build of the library test \
         target at src/lib.rs did not read that laid file",
        "a laid file that the build takes away",
    );
    lacks(
        &format!(
            "record src/lib.rs src/kind/form.rs src/kind/form.start.rs src/kind/measure.rs; \
             {own}; closing"
        ),
        "the record RECORD does not name src/kind/deep/part.rs, so the build of the library \
         test target at src/lib.rs did not read that laid file",
        "a record that leaves out one laid file that is not the exchanged one",
    );
    assert_eq!(differing.into_inner(), Vec::<String>::new());

    // An answer that passes gives the row's good line behind the four starts of a row.
    let passes = |plan: &str, context: &str| {
        fs::remove_file(fixture.root.join("bin/cargo.args")).unwrap();
        fixture.plan("one", &format!("{plan}\n"));
        let passed = format!("one: compiles over {}{READ}\n", fixture.start);
        assert_eq!(fixture.run(&rows), (0, passed, String::new()), "{context}");
        assert_eq!(fixture.recorded("cargo.args"), pair("one"), "{context}");
        assert_eq!(fixture.left(), (Vec::new(), 1), "{context}");
    };
    // A record that names each laid source file behind
    // `./` or by its whole path, but for one that stands plain, passes.
    let spelled = "record \"$(pwd)/src/lib.rs\" ./src/kind/deep/part.rs ./src/kind/form.rs \
                   \"$(pwd)/src/kind/form.start.rs\" src/kind/measure.rs";
    passes(
        &format!("{spelled}; {own}; closing"),
        "a record that names files behind ./ and by their whole paths",
    );
    // Another unit's artifact line, with an output and a record of its own that names no laid
    // file, and a line with a target's name alone, both ahead of the row's own, change nothing.
    let beside = format!(
        "held=$unit; unit=${{unit%/*}}/libother-$hash.rmeta; record other/src/lib.rs; {other}; \
         unit=$held; printf '%s\\n' '{{\"reason\":\"compiler-artifact\",\"target\":{{\"name\":\
         \"one\"}}}}'; {named}; {own}; closing"
    );
    passes(
        &beside,
        "two lines of no unit of the row beside the row's own",
    );
}

/// A row's list of unread files is held as a set of the row's laid source files. An entry that
/// names no laid source file, as one whose file is gone while the list keeps its name, gives
/// the row `no verdict` with the entry named, at exit 3, over the stand-in's good answer: a
/// check that asks the list only about the files it finds passes the entry over and prints
/// `compiles over` with a second count short of the list. An entry that stands twice gives `no
/// verdict` as well, over a record that leaves its file out, where the same check counts the
/// file once and prints `compiles over`.
#[test]
fn an_entry_of_the_row_s_list_that_is_not_one_laid_source_file_once_gets_no_verdict() {
    let Some(fixture) = Fixture::admitted() else {
        return;
    };
    let mut row = fixture.row("one");
    row.unread = &["src/kind/absent.rs"];
    let absent = "one: no verdict: the row states src/kind/absent.rs as read by no build of its \
                  start form, and the row lays no source file at that path\n";
    assert_eq!(fixture.run(&[row]), (3, absent.to_owned(), String::new()));
    row.unread = &["src/kind/measure.rs", "src/kind/measure.rs"];
    fixture.plan(
        "one",
        "record src/lib.rs src/kind/deep/part.rs src/kind/form.rs src/kind/form.start.rs\n\
         artifact \"$(pwd)/src/lib.rs\" true \"$asked\"\nclosing\n",
    );
    let twice = "one: no verdict: the row states src/kind/measure.rs more than once as read by \
                 no build of its start form\n";
    assert_eq!(fixture.run(&[row]), (3, twice.to_owned(), String::new()));
    assert_eq!(fixture.left(), (Vec::new(), 1));
}

/// A row's list of unread files is held to the record in both directions. A laid source file
/// that the row states as read by no build of its start form, and that the record of the row's
/// unit names all the same, gives the row `no verdict` with the record and the file named, at
/// exit 3: the list no longer fits the sources. A check that takes the list as given counts the
/// file as unread and prints `compiles over`. The stand-in's good answer names each laid source
/// file, the listed one among them, and the expected record is below the working directory the
/// stand-in recorded.
#[test]
fn a_file_the_row_states_as_unread_that_the_record_names_gets_no_verdict() {
    let Some(fixture) = Fixture::admitted() else {
        return;
    };
    let mut row = fixture.row("one");
    row.unread = &["src/kind/measure.rs"];
    let found = fixture.run(&[row]);
    let cwd = fixture.recorded("cargo.cwd");
    let tree = cwd.lines().last().expect("the build started");
    let named = format!(
        "one: no verdict: the record {tree}/target/debug/deps/one-0123456789abcdef.d names \
         src/kind/measure.rs, which the row states as read by no build of its start form\n"
    );
    assert_eq!(found, (NO_VERDICT, named, String::new()));
    assert_eq!(fixture.left(), (Vec::new(), 1));
}

/// The library root of the package that Cargo builds in a case, at its start commit: an item
/// compiled under debug assertions alone, and the line the module's line is laid ahead of.
const ASSERTED: &str = "#[cfg(debug_assertions)]\npub fn asserted() {}\nmod last;\n";

/// A start form that calls the item of [`ASSERTED`], on its second line.
const CALLS: &str = "pub fn call() {\n    crate::asserted();\n}\n";

/// The root file of the laid module of a case that Cargo builds, where it declares the
/// exchanged form as a module.
const DECLARES: &str = "mod form;\n";

/// The Cargo configuration of a start tree that sets the debug assertions of the test profile
/// for the package itself, which stands above the value of the profile.
fn asserting(value: bool) -> String {
    format!("[profile.test.package.one]\ndebug-assertions = {value}\n")
}

/// A pass counts where the profile of its unit states the debug assertions it asked for. The
/// tool states them on
/// Cargo's command line, and a profile setting for the package itself stands above that. Each
/// of the two rows states that setting in the Cargo configuration of its own start tree, one on
/// and one off, so no configuration file above the tree decides it. With the setting on, the
/// second pass compiles the
/// unit with the debug assertions on, ends well and names no error in a laid line that calls an
/// item compiled
/// under debug assertions alone. Cargo's artifact line states the assertions of the unit's
/// profile,
/// and the row gets `no verdict` by them, where a check of the exit and the errors alone prints
/// `compiles over`. With the setting off, the first pass compiles the unit without them and
/// names the error in the laid file, by
/// the start form's path at `HEAD`, at exit 1. A real Cargo runs both builds
/// ([`Fixture::compiled_by_cargo`]), and neither row compiles.
#[test]
fn a_pass_that_cargo_compiled_with_other_debug_assertions_than_it_asked_for_gets_no_verdict() {
    let module = [DECLARES, CALLS];
    let Some(fixture) = Fixture::compiled_by_cargo(ASSERTED, module, &asserting(false)) else {
        return;
    };
    let (exit, out, said) = fixture.run(&[fixture.cargo_row()]);
    let broken = out.starts_with("one: src/kind/form.start.rs:2: error[E0425]: ");
    assert!(broken && out.lines().count() == 1, "{out}");
    assert_eq!((exit, said), (BROKEN, String::new()), "{out}");
    assert_eq!(fixture.left(), (Vec::new(), 1));

    let Some(fixture) = Fixture::compiled_by_cargo(ASSERTED, module, &asserting(true)) else {
        return;
    };
    let unasked = "one: no verdict: the pass asked for debug assertions off, and the build \
                   compiled the library test target at src/lib.rs with them on\n";
    assert_eq!(
        fixture.run(&[fixture.cargo_row()]),
        (NO_VERDICT, unasked.to_owned(), String::new())
    );
    assert_eq!(fixture.left(), (Vec::new(), 1));
}

/// A pass counts where its control build shows the mode that the compiler ran in. A flag of
/// the start tree's Cargo configuration, `-C debug-assertions=yes` among the `rustflags` of the
/// table `target.'cfg(all())'`,
/// stands behind the profile's own flag on the compiler's command line. That table holds on
/// every host and is joined with a target table of a file above the tree, where
/// `build.rustflags` gives way to such a table, as to the one of this repository's own
/// configuration on aarch64. The second pass's
/// artifact line states the debug assertions off, as the pass asked, its build ends well, and
/// the compiler ran with them on. The control build's marker gives the error of that mode, and
/// the row gets `no verdict` by it, where a check of what the build states prints `compiles
/// over`. A real Cargo runs the builds ([`Fixture::compiled_by_cargo`]).
#[test]
fn a_pass_whose_compiler_ran_in_the_other_mode_gets_no_verdict_by_its_control_build() {
    let flagged = "[target.'cfg(all())']\nrustflags = [\"-C\", \"debug-assertions=yes\"]\n";
    let module = [DECLARES, "pub fn call() {}\n"];
    let Some(fixture) = Fixture::compiled_by_cargo("mod last;\n", module, flagged) else {
        return;
    };
    let other = "one: no verdict: the pass asked for debug assertions off, and the compiler of \
                 its control build ran with them on\n";
    assert_eq!(
        fixture.run(&[fixture.cargo_row()]),
        (NO_VERDICT, other.to_owned(), String::new())
    );
    assert_eq!(fixture.left(), (Vec::new(), 1));
}

/// A pass counts where its control build shows that the compiler compiled the exchanged form.
/// The laid module takes the exchanged form in as text alone, by `include_str!`, and the start
/// form holds an error of type. Each build of a pass ends well and its record names the
/// exchanged form, which the compiler read and did not compile. The marker is text there as
/// well, so the control build ends well, and the row gets `no verdict` by that, where a check
/// of the record alone prints `compiles over`. A real Cargo runs the builds
/// ([`Fixture::compiled_by_cargo`]).
#[test]
fn an_exchanged_form_that_the_build_reads_as_text_alone_gets_no_verdict() {
    let includes = "pub const FORM: &str = include_str!(\"form.rs\");\n";
    let mistyped = "pub fn call() -> u32 {\n    \"no number\"\n}\n";
    let module = [includes, mistyped];
    let Some(fixture) = Fixture::compiled_by_cargo("mod last;\n", module, "") else {
        return;
    };
    let text = "one: no verdict: the control build of the pass with debug assertions on ended \
                well, so the build read the exchanged form src/kind/form.rs and did not compile \
                it\n";
    assert_eq!(
        fixture.run(&[fixture.cargo_row()]),
        (NO_VERDICT, text.to_owned(), String::new())
    );
    assert_eq!(fixture.left(), (Vec::new(), 1));
}

/// A pass counts where the build read the exchanged file. With the module's line laid behind a
/// condition that is false on the host, the record of the row's unit does not name the
/// exchanged file: the
/// row gets `no verdict` with the record and the file named, where a check of the exit and the
/// errors alone prints `compiles over`. With the condition true the row compiles, behind the
/// control build of each pass, and its line
/// counts the start form under its own name, which no `mod` line names, as the one laid file
/// the row states as unread. A real Cargo runs both builds
/// ([`Fixture::compiled_by_cargo`]), and this row is the one of the cases it builds that prints
/// the good line.
#[test]
fn a_build_that_did_not_read_the_exchanged_file_gets_no_verdict() {
    let module = [DECLARES, "pub fn call() {}\n"];
    let gated = |condition: &str| format!("#[cfg({condition})]\nmod last;\n");
    let Some(fixture) = Fixture::compiled_by_cargo(&gated("target_os = \"linux\""), module, "")
    else {
        return;
    };
    let passed = format!(
        "one: compiles over {}: the build read 2 laid source files, and the row states 1 as \
         unread\n",
        fixture.start
    );
    assert_eq!(
        fixture.run(&[fixture.cargo_row()]),
        (0, passed, String::new())
    );
    assert_eq!(fixture.left(), (Vec::new(), 1));

    let lib = gated("not(target_os = \"linux\")");
    let Some(fixture) = Fixture::compiled_by_cargo(&lib, module, "") else {
        return;
    };
    let (exit, out, said) = fixture.run(&[fixture.cargo_row()]);
    let record = format!(
        "one: no verdict: the record {}/kestrike-start-form-",
        fixture.tmp.display()
    );
    let unread = ".d does not name src/kind/form.rs, so the build of the library test target at \
                  src/lib.rs did not read that laid file\n";
    let named = out.starts_with(&record) && out.ends_with(unread) && out.lines().count() == 1;
    assert!(named, "{out}");
    assert_eq!((exit, said), (NO_VERDICT, String::new()), "{out}");
    assert_eq!(fixture.left(), (Vec::new(), 1));
}

/// What a control build appends to the exchanged form, as the guide states it: a line feed,
/// and two items, each an attribute of the debug assertions and a `compile_error!` with the
/// text of its mode.
const MARKER: &str = "\n#[cfg(debug_assertions)]\n\
    compile_error!(\"start-form-overlays control: debug assertions on\");\n\
    #[cfg(not(debug_assertions))]\n\
    compile_error!(\"start-form-overlays control: debug assertions off\");\n";

/// A pass counts only behind its control build. The tool appends the marker to the exchanged
/// form in the start tree, starts the pass's own build once more and counts the pass where
/// that build fails by the marker's error of the mode the pass asked for, at the marker's line
/// in the exchanged form, and by no error of the other mode; then the exchanged form holds the
/// start form's bytes again, ahead of the next build. The stand-in for Cargo answers a control
/// build as a compiler answers the file it finds, and the first row keeps the exchanged form
/// as each of the four builds found it.
///
/// Each other answer to a control build gives the row `no verdict` at exit 3, with the pass
/// named, and starts no further build. A control build that ends well read the exchanged form
/// and did not compile it: a check with no control build prints `compiles over`. The error of
/// the other mode, alone or beside the one that was asked for, says that the compiler ran in
/// the other mode, in the first pass and in the second. A control build that fails by another
/// error, by the marker's text at another line or by no compiler error gives its first error's
/// line or Cargo's exit. A control build at the supervisor's limit gives the limit's line, and
/// one whose stop the supervisor's end does not confirm ends the row and is said on standard
/// error. And an exchanged form that does not take its bytes back ends the row by its path.
///
/// Two answers hold the control build to the laid bytes and to whole messages. A pass whose
/// own build wrote the exchanged form gets `no verdict` ahead of the marker, with no control
/// build started: a check that marks whatever the file holds and then writes the lay's bytes
/// back prints `compiles over` for a build of other bytes. And a control build whose messages
/// end behind the marker's error, with no closing line, gets `no verdict`: a check that takes
/// the marker's error from messages that are cut prints `compiles over`.
#[test]
fn a_pass_counts_only_behind_a_control_build_that_fails_by_the_marker_of_its_mode() {
    let Some(fixture) = Fixture::admitted() else {
        return;
    };
    let rows = [fixture.row("one")];
    fixture.plan("control", "cat \"$form\" > \"$0.marked.$asked\"\nrefused\n");
    fixture.plan("one", "cat \"$form\" >> \"$0.forms\"\ngood\n");
    let passed = format!("one: compiles over {}{READ}\n", fixture.start);
    assert_eq!(fixture.run(&rows), (0, passed, String::new()));
    let marked = format!("{START_FORM}{MARKER}");
    for asked in ["true", "false"] {
        let found = fixture.recorded(&format!("cargo.marked.{asked}"));
        assert_eq!(
            found, marked,
            "the exchanged form of the control build of {asked}"
        );
    }
    assert_eq!(
        fixture.recorded("cargo.forms"),
        START_FORM.repeat(2),
        "each pass builds the bytes the lay wrote"
    );
    assert_eq!(fixture.recorded("cargo.args"), pair("one"));
    assert_eq!(fixture.left(), (Vec::new(), 1));

    let exit_file = fixture.root.join("bin/tools.exit");
    // The row's line of `cause`, with the start tree's path for `TREE`, what standard error
    // took and the count of Cargo starts, for a row whose builds run `plan` and whose control
    // builds run `control`.
    let turned_down = |plan: &str, control: &str, cause: &str, said: &str, starts: usize| {
        let _ = fs::remove_file(&exit_file);
        fs::remove_file(fixture.root.join("bin/cargo.args")).unwrap();
        fixture.plan("one", plan);
        fixture.plan("control", control);
        let found = fixture.run(&rows);
        let cwd = fixture.recorded("cargo.cwd");
        let tree = cwd.lines().last().expect("the build started");
        let line = format!("one: no verdict: {}\n", cause.replace("TREE", tree));
        let said = said.replace("TREE", tree);
        assert_eq!(found, (3, line, said), "{control}");
        let started = fixture.recorded("cargo.args").lines().count();
        assert_eq!(started, starts, "the starts of Cargo: {control}");
        assert_eq!(fixture.left(), (Vec::new(), 1), "{control}");
    };
    let control =
        |asked: &str| format!("the control build of the pass with debug assertions {asked}");
    let ran = |asked: &str, had: &str| {
        format!(
            "the pass asked for debug assertions {asked}, and the compiler of its control build \
             ran with them {had}"
        )
    };
    let text = format!(
        "{} ended well, so the build read the exchanged form src/kind/form.rs and did not \
         compile it",
        control("on")
    );
    turned_down("good\n", "good\n", &text, "", 2);
    turned_down("good\n", "refused false\n", &ran("on", "off"), "", 2);
    turned_down("good\n", "refused true\n", &ran("off", "on"), "", 4);
    let both = "(refused true) | head -n 1\nrefused false\n";
    turned_down("good\n", both, &ran("on", "off"), "", 2);
    let laid = message(
        "E0599",
        "no method named ring",
        Some(("src/kind/measure.rs", 4)),
        None,
    );
    let unmarked = format!(
        "{} failed without the marker's error: src/kind/measure.rs:4: error[E0599]: no method \
         named ring",
        control("on")
    );
    turned_down("good\n", &failing(&[laid]), &unmarked, "", 2);
    let moved = "(refused) | sed 's/\"line_start\":[0-9]*/\"line_start\":1/'\nexit 101\n";
    let elsewhere = format!(
        "{} failed without the marker's error: src/kind/form.start.rs:1: error: \
         start-form-overlays control: debug assertions on",
        control("on")
    );
    turned_down("good\n", moved, &elsewhere, "", 2);
    let silent = "echo 'error: could not compile' >&2\nexit 101\n";
    let unnamed = format!(
        "{} failed with no compiler error, Cargo's exit 101",
        control("on")
    );
    turned_down("good\n", silent, &unnamed, "error: could not compile\n", 2);
    // The stand-in for the supervisor reads its exit file at its start, so a file that the
    // pass's build writes is the exit of the control build's supervisor.
    let at_exit = |code: u8| format!("good\necho {code} > \"${{0%cargo}}tools.exit\"\n");
    let limit = format!("the build passed its limit of {LIMIT}");
    turned_down(&at_exit(124), "refused\n", &limit, "", 2);
    let unconfirmed = format!(
        "the stop of {} is not confirmed: the supervisor's exit 125",
        control("on")
    );
    let unstopped = "start-form-overlays: TREE: the build's stop is not confirmed (the \
                     supervisor's exit 125), so a process of it can still run and write there\n";
    turned_down(&at_exit(125), "refused\n", &unconfirmed, unstopped, 2);
    let taken = "(refused)\nrm \"$form\"\nmkdir \"$form\"\nexit 101\n";
    turned_down(
        "good\n",
        taken,
        "TREE/src/kind/form.rs: IsADirectory",
        "",
        2,
    );
    let rewritten = "printf 'a form of the build\\n' > \"$form\"\ngood\n";
    let unlaid = "the exchanged form src/kind/form.rs does not hold the bytes that the lay wrote, \
                  behind the build of the pass with debug assertions on";
    turned_down(rewritten, "refused\n", unlaid, "", 1);
    let cut = format!(
        "{}: Cargo's messages hold no closing line of a build that failed",
        control("on")
    );
    turned_down("good\n", "(refused) | head -n 1\nexit 101\n", &cut, "", 2);
}

/// The marker's error counts only as an error of the row's own unit. The control build's
/// messages hold the marker's error of the mode that was asked for, at the marker's line in the
/// exchanged form, under the library root of another unit, as a build prints it whose own unit
/// takes the exchanged form in as text while another unit compiles it. The row gets `no
/// verdict` with the pass named, and no further build starts, where a check that reads an
/// error and not the unit that gave it prints `compiles over`.
#[test]
fn the_marker_s_error_of_another_unit_than_the_row_s_own_gets_no_verdict() {
    let Some(fixture) = Fixture::admitted() else {
        return;
    };
    let rows = [fixture.row("one")];
    fixture.plan("control", "root=$(pwd)/other/src/lib.rs\nrefused\n");
    let foreign = "one: no verdict: the control build of the pass with debug assertions on \
                   failed by the marker's error of another unit than the library test target \
                   at src/lib.rs\n";
    assert_eq!(fixture.run(&rows), (3, foreign.to_owned(), String::new()));
    assert_eq!(
        fixture.recorded("cargo.args").lines().count(),
        2,
        "the first pass and its control build"
    );
    assert_eq!(fixture.left(), (Vec::new(), 1));
}

/// A signal recorded while a control build runs ends the row as it ends a pass. The stand-in
/// for Cargo marks the start of the first pass's control build and runs on until a signal ends
/// it; the case records SIGTERM then. The tool sends the build's supervisor SIGTERM, starts no
/// further build, removes the row's directory with the marked tree in it, says on standard
/// error that the supervisor's end confirms no stop, and exits 143 with no line of the row. A
/// check that reads a control build's messages behind a signal and goes on to the second pass
/// starts a third build.
#[test]
fn a_signal_in_a_control_build_ends_the_row_and_leaves_no_marked_tree() {
    let Some(fixture) = Fixture::admitted() else {
        return;
    };
    let rows = [fixture.row("one")];
    fixture.plan(
        "control",
        ": > \"$0.controlling\"\nn=0\n\
         while [ \"$n\" -lt 1200 ]; do sleep 0.05; n=$((n + 1)); done\n",
    );
    let [controlling, recorded] =
        ["cargo.controlling", "cargo.recorded"].map(|name| fixture.root.join("bin").join(name));
    let found = fixture.run_signalled(&rows, [&controlling, &recorded]);
    let cwd = fixture.recorded("cargo.cwd");
    let tree = cwd.lines().last().expect("the build started");
    let said = format!(
        "start-form-overlays: {tree}: the build's stop is not confirmed (signal 15 ended the \
         supervisor), so a process of it can still run and write there\n\
         start-form-overlays: signal 15\n"
    );
    assert_eq!(found, (143, String::new(), said));
    assert_eq!(
        fixture.recorded("cargo.args").lines().count(),
        2,
        "the first pass and its control build, and no build behind the signal"
    );
    assert_eq!(fixture.left(), (Vec::new(), 1), "nothing is left");
}

/// The unit's record is opened as a regular file of a bounded size. A record that is a pipe
/// gives the row `no verdict` by its path and ends the run: the tool's core runs in a second
/// process of the test executable, and a read that opens the record as it stands waits at the
/// pipe for a writer that never comes, past the case's bound. A record above the bound of 16
/// MiB gives the row `no verdict` by its path as well, where a read of the whole file takes
/// each byte and then names a file that is no dependency file. The expected record is below
/// the working directory the stand-in recorded.
#[test]
fn a_record_that_is_a_pipe_or_passes_the_bound_gets_no_verdict_by_its_path() {
    const NAME: &str = "a_record_that_is_a_pipe_or_passes_the_bound_gets_no_verdict_by_its_path";
    if started_again(SIGNAL_START).is_some() {
        signal_role();
    }
    let limit = std::time::Duration::from_secs(60);
    let Some(fixture) = Fixture::admitted() else {
        return;
    };
    let record = "\"${unit%/*}/one-$hash.d\"";
    let named = |cause: &str| {
        let cwd = fixture.recorded("cargo.cwd");
        let tree = cwd.lines().last().expect("the build started");
        format!("one: no verdict: {tree}/target/debug/deps/one-0123456789abcdef.d {cause}\n")
    };
    fixture.plan("one", &format!("good\nrm {record}\nmkfifo {record}\n"));
    let said = fixture.root.join("role.stderr");
    let defaults = ["--default-signal=INT,HUP,TERM"];
    let (mut role, start) = role_of(NAME, &fixture, &defaults, &[], &said);
    let ended = ended_within(&mut role, limit / 3);
    start.expect_taken();
    let ended = ended.expect("the open of a record that is a pipe does not wait for a writer");
    let out = fs::read_to_string(fixture.root.join("role.stdout")).unwrap_or_default();
    let said = fs::read_to_string(&said).unwrap();
    let found = (ended.code(), out, said);
    let pipe = named("is no regular file");
    assert_eq!(found, (Some(3), pipe, String::new()));
    assert_eq!(fixture.left(), (Vec::new(), 1));

    let rows = [fixture.row("one")];
    fixture.plan(
        "one",
        &format!("good\nhead -c 16777217 /dev/zero > {record}\n"),
    );
    let found = fixture.run(&rows);
    let large = named("holds more than 16777216 bytes");
    assert_eq!(found, (3, large, String::new()));
    assert_eq!(fixture.left(), (Vec::new(), 1));
}

/// A name of the record counts for a laid file only where the file system reaches that file
/// by it. The build makes a link below the laid module to a directory outside the start tree,
/// and its record names `src/kind/link/../measure.rs` in the place of the laid
/// `src/kind/measure.rs`: the text of that name cancels to the laid file's, and the file system
/// reaches a file beside the link's target. The row gets `no verdict` by the laid file's name,
/// where a check that compares the name's text prints `compiles over`. The expected record is
/// below the working directory the stand-in recorded.
#[test]
fn a_name_of_the_record_that_is_a_laid_file_s_by_its_text_alone_does_not_count() {
    let Some(fixture) = Fixture::admitted() else {
        return;
    };
    let rows = [fixture.row("one")];
    fixture.plan(
        "one",
        "mkdir -p ../away/deep\n: > ../away/measure.rs\n\
         ln -s ../../../away/deep src/kind/link\n\
         record src/lib.rs src/kind/deep/part.rs src/kind/form.rs src/kind/form.start.rs \
         src/kind/link/../measure.rs\n\
         artifact \"$(pwd)/src/lib.rs\" true \"$asked\"\nclosing\n",
    );
    let found = fixture.run(&rows);
    let cwd = fixture.recorded("cargo.cwd");
    let tree = cwd.lines().last().expect("the build started");
    let unnamed = format!(
        "one: no verdict: the record {tree}/target/debug/deps/one-0123456789abcdef.d does not \
         name src/kind/measure.rs, so the build of the library test target at src/lib.rs did \
         not read that laid file\n"
    );
    assert_eq!(found, (3, unnamed, String::new()));
    assert_eq!(fixture.recorded("cargo.args").lines().count(), 1);
    assert_eq!(fixture.left(), (Vec::new(), 1));
}

/// A file under a laid path that is changed and not committed, or that Git does not track,
/// refuses its row ahead of the worktree: the tool lays `HEAD`'s blobs, so a pass would be read
/// for other bytes than the working files hold. So does a changed `Cargo.lock` for a row that
/// takes `HEAD`'s, a changed file beside the digest script of a row with an install, a file that
/// carries an index mark, under which the status passes over its change, and a status that Git
/// warned beside, which lists less than the laid paths hold.
#[test]
fn a_laid_file_changed_and_not_committed_is_refused_ahead_of_the_worktree() {
    let Some(fixture) = Fixture::admitted() else {
        return;
    };
    let rows = [fixture.row("one")];
    fixture.write("src/kind/measure.rs", "a change that is not committed\n");
    let changed = "one: no verdict: src/kind/measure.rs is changed and not committed\n";
    assert_eq!(
        fixture.run(&rows),
        (NO_VERDICT, changed.to_owned(), String::new())
    );
    fixture.git(&["checkout", "--quiet", "--", "src/kind/measure.rs"]);
    fixture.write("src/kind/added.rs", "a file Git does not track\n");
    let added = "one: no verdict: src/kind/added.rs is changed and not committed\n";
    assert_eq!(
        fixture.run(&rows),
        (NO_VERDICT, added.to_owned(), String::new())
    );
    fs::remove_file(fixture.top.join("src/kind/added.rs")).unwrap();

    let mut locked = fixture.row("one");
    locked.lock = Lock::Head;
    fixture.write("Cargo.lock", "a lock that is not committed\n");
    let lock = "one: no verdict: Cargo.lock is changed and not committed\n";
    assert_eq!(
        fixture.run(&[locked]),
        (NO_VERDICT, lock.to_owned(), String::new())
    );
    fixture.git(&["checkout", "--quiet", "--", "Cargo.lock"]);

    // A marked file: the status reads clean over its change, and the index names the mark. The
    // second is the digest script of a row with an install, which the row reads from the working
    // file.
    let mut installed = fixture.row("one");
    installed.install = Some(Install {
        records: "records",
        script: "native/digest.sh",
    });
    fixture.write("native/beside.txt", "a change beside the digest script\n");
    let beside = "one: no verdict: native/beside.txt is changed and not committed\n";
    assert_eq!(
        fixture.run(&[installed]),
        (NO_VERDICT, beside.to_owned(), String::new())
    );
    fixture.git(&["checkout", "--quiet", "--", "native/beside.txt"]);
    for (path, row) in [
        ("src/kind/measure.rs", fixture.row("one")),
        ("native/digest.sh", installed),
    ] {
        for mark in ["--assume-unchanged", "--skip-worktree"] {
            fixture.git(&["update-index", mark, path]);
            fixture.write(path, "a change behind an index mark\n");
            let status = fixture.git(&["status", "--porcelain"]);
            assert_eq!(status, "", "premise: the status passes over {path}");
            let marked = format!(
                "one: no verdict: {path} carries an index mark, so its working file is not \
                 compared\n"
            );
            assert_eq!(
                fixture.run(&[row]),
                (NO_VERDICT, marked, String::new()),
                "{mark}"
            );
            fixture.git(&["update-index", &mark.replacen("--", "--no-", 1), path]);
            fixture.git(&["checkout", "--quiet", "--", path]);
        }
    }

    // A directory under a laid path that the status read can search and cannot list: Git warns,
    // lists nothing of it and exits with success, so the status is not the whole of the laid path.
    let unlisted = fixture.top.join("src/kind/unlisted");
    fs::create_dir(&unlisted).unwrap();
    fs::write(
        unlisted.join("untracked.rs"),
        "a file the status cannot list\n",
    )
    .unwrap();
    fs::set_permissions(&unlisted, fs::Permissions::from_mode(0o111)).unwrap();
    let listable = fs::read_dir(&unlisted).is_ok();
    let (exit, warned, said) = fixture.run(&rows);
    fs::set_permissions(&unlisted, fs::Permissions::from_mode(0o755)).unwrap();
    fs::remove_dir_all(&unlisted).unwrap();
    assert_eq!((exit, said.as_str()), (NO_VERDICT, ""));
    // A process that lists every directory, root among them, meets no warning and lists the file.
    match listable {
        true => assert!(
            warned.ends_with(" is changed and not committed\n"),
            "{warned}"
        ),
        false => assert!(
            warned.lines().count() == 1
                && warned.starts_with("one: no verdict: ")
                && warned.contains("status")
                && warned.contains("unlisted")
                && !warned.contains("is changed and not committed"),
            "{warned}"
        ),
    }
    assert_eq!(fixture.recorded("cargo.args"), "", "no build starts");
    assert_eq!(fixture.left(), (Vec::new(), 1), "no worktree was made");
}

/// An error in the start tree's exchanged file is named by the start form's path at `HEAD`, with
/// its line, and an error inside a macro expansion by the laid file that holds the call. Beside a
/// row with no verdict the run prints both rows' lines and exits 1, whichever row comes first: an
/// exit taken from the last row alone would be 3 in one of the two orders.
#[test]
fn a_broken_row_and_a_row_with_no_verdict_give_both_lines_and_exit_1_in_either_order() {
    let Some(fixture) = Fixture::admitted() else {
        return;
    };
    let exchanged = message(
        "E0599",
        "no method named ring",
        Some(("src/kind/form.rs", 7)),
        None,
    );
    let expanded = message(
        "E0560",
        "struct has no field named rest",
        Some(("src/cell.rs", 2)),
        Some(("src/kind/measure.rs", 12)),
    );
    fixture.plan("one", &failing(&[exchanged, expanded]));
    let mut shallow = fixture.row("two");
    shallow.overlay.start = ABSENT;
    let broken = "one: src/kind/form.start.rs:7: error[E0599]: no method named ring\n\
                  one: src/kind/measure.rs:12: error[E0560]: struct has no field named rest\n";
    let absent = format!("two: no verdict: the start commit {ABSENT} is not in this checkout\n");
    let first = fixture.run(&[fixture.row("one"), shallow]);
    assert_eq!(first, (BROKEN, format!("{broken}{absent}"), String::new()));
    let second = fixture.run(&[shallow, fixture.row("one")]);
    assert_eq!(second, (BROKEN, format!("{absent}{broken}"), String::new()));

    // An error with two primary spans is a break where either stands in a laid file, in both
    // orders of the two; a laid span that is not primary places nothing.
    let [outside, laid] =
        [("src/cell.rs", 9), ("src/kind/deep/part.rs", 3)].map(|at| span(at, "null"));
    let unprimary = laid.replace("\"is_primary\":true", "\"is_primary\":false");
    let part = "one: src/kind/deep/part.rs:3: error[E0308]: mismatched types\n";
    for spans in [format!("{outside},{laid}"), format!("{laid},{outside}")] {
        let two = message_of("error", "E0308", "mismatched types", &spans);
        fixture.plan("one", &failing(&[two]));
        let found = fixture.run(&[fixture.row("one")]);
        assert_eq!(found, (BROKEN, part.to_owned(), String::new()), "{spans}");
    }
    let beside = message_of(
        "error",
        "E0308",
        "mismatched types",
        &format!("{outside},{unprimary}"),
    );
    fixture.plan("one", &failing(&[beside]));
    let unplaced = "one: no verdict: an error outside the laid files: src/cell.rs:9: \
                    error[E0308]: mismatched types\n";
    assert_eq!(
        fixture.run(&[fixture.row("one")]),
        (NO_VERDICT, unplaced.to_owned(), String::new())
    );
    assert_eq!(fixture.left(), (Vec::new(), 1));
}

/// The tool brings each path that a compiler message names to one form ahead of every match, so
/// a file is known by where it stands and not by its path's text: a path that enters a laid
/// directory and leaves it by `..` is outside the laid files, and a laid file behind `./` or
/// behind the start tree's own path is laid. The exchanged file is named by the start form's path
/// behind the same form, a call site goes through it as a primary span does, and a path that `..`
/// leads out of the start tree keeps the compiler's words and is outside. The stand-in for Cargo
/// prints the start tree's path from its working directory, and the expected tree is the working
/// directory it recorded.
#[test]
fn an_error_s_path_is_brought_to_one_form_ahead_of_every_match() {
    let Some(fixture) = Fixture::admitted() else {
        return;
    };
    let rows = [fixture.row("one")];
    // A failing build whose messages name the start tree's path as `$tree`.
    let ran = |messages: &[String]| {
        let plan = format!(
            "tree=$(pwd)\ncat <<MESSAGES\n{}\nMESSAGES\nexit 101\n",
            messages.join("\n")
        );
        fixture.plan("one", &plan);
        fixture.run(&rows)
    };
    let gone =
        |at: &str, line: u64| message("E0425", "cannot find value gone", Some((at, line)), None);
    let ring =
        |at: &str, line: u64| message("E0599", "no method named ring", Some((at, line)), None);

    let left = ran(&[gone("src/kind/../volume.rs", 3)]);
    let outside = "one: no verdict: an error outside the laid files: src/volume.rs:3: \
                   error[E0425]: cannot find value gone\n";
    assert_eq!(
        left,
        (NO_VERDICT, outside.to_owned(), String::new()),
        "a path that leaves a laid directory by .."
    );
    let laid = "one: src/kind/measure.rs:4: error[E0599]: no method named ring\n";
    for at in ["./src/kind/measure.rs", "$tree/src/kind/measure.rs"] {
        let found = ran(&[ring(at, 4)]);
        assert_eq!(found, (BROKEN, laid.to_owned(), String::new()), "{at}");
    }
    let exchanged = "one: src/kind/form.start.rs:7: error[E0599]: no method named ring\n";
    assert_eq!(
        ran(&[ring("src/kind/deep/../form.rs", 7)]),
        (BROKEN, exchanged.to_owned(), String::new()),
        "the exchanged file behind .."
    );
    let expanded = message(
        "E0560",
        "struct has no field named rest",
        Some(("src/cell.rs", 2)),
        Some(("./src/kind/measure.rs", 12)),
    );
    let site = "one: src/kind/measure.rs:12: error[E0560]: struct has no field named rest\n";
    assert_eq!(
        ran(&[expanded]),
        (BROKEN, site.to_owned(), String::new()),
        "a call site behind ./"
    );
    let found = ran(&[gone("$tree/../beside.rs", 1)]);
    let cwd = fixture.recorded("cargo.cwd");
    let tree = cwd.lines().last().expect("the build started");
    let beside = format!(
        "one: no verdict: an error outside the laid files: {tree}/../beside.rs:1: \
         error[E0425]: cannot find value gone\n"
    );
    assert_eq!(
        found,
        (NO_VERDICT, beside, String::new()),
        "a path that .. leads out of the start tree"
    );
    assert_eq!(fixture.left(), (Vec::new(), 1));
}

/// A row whose start commit tracks no lock takes `HEAD`'s, which Cargo adapts once. A lock that
/// leaves a package of `HEAD`'s out builds, and one that adds a package, or holds one at another
/// version, refuses the row ahead of its build.
#[test]
fn a_lock_that_cargo_adapts_by_adding_or_moving_a_package_refuses_the_row() {
    let Some(fixture) = Fixture::admitted() else {
        return;
    };
    let mut row = fixture.row("one");
    row.lock = Lock::Head;
    let rows = [row];
    let cut = "cat > Cargo.lock <<'LOCK'\nversion = 4\n\n[[package]]\nname = \"kept\"\n\
               version = \"1.0.0\"\nsource = \"registry+https://example.invalid/index\"\n\
               checksum = \"aa\"\nLOCK\n";
    fixture.plan("metadata", cut);
    let passed = format!("one: compiles over {}{READ}\n", fixture.start);
    assert_eq!(fixture.run(&rows), (0, passed, String::new()));
    let ran = fixture.recorded("cargo.args");
    let both = format!("metadata --format-version 1\n{}", pair("one"));
    assert_eq!(
        ran, both,
        "the lock is adapted once, ahead of the locked build"
    );

    fixture.plan("metadata", &cut.replace("1.0.0", "1.0.1"));
    let moved = "one: no verdict: Cargo adds or moves the package kept 1.0.1 in the lock it \
                 adapts from HEAD's\n";
    assert_eq!(
        fixture.run(&rows),
        (NO_VERDICT, moved.to_owned(), String::new())
    );
    assert_eq!(
        fixture.recorded("cargo.args").lines().count(),
        6,
        "no build of that row"
    );
    let more = cut.replace(
        "LOCK\n",
        "\n[[package]]\nname = \"added\"\nversion = \"3.0.0\"\nLOCK\n",
    );
    fixture.plan("metadata", &more);
    let added = "one: no verdict: Cargo adds or moves the package added 3.0.0 in the lock it \
                 adapts from HEAD's\n";
    assert_eq!(
        fixture.run(&rows),
        (NO_VERDICT, added.to_owned(), String::new())
    );
    assert_eq!(
        fixture.recorded("cargo.args").lines().count(),
        7,
        "no build of that row"
    );
    assert_eq!(fixture.left(), (Vec::new(), 1));
    let rows = packages(LOCK).expect("the fixture's lock reads");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1], ["left-out", "2.0.0", "", ""].map(str::to_owned));
}

/// The lock's reader refuses a lock it cannot compare whole. A package under a table header
/// other than `[[package]]`, as one with a space inside its brackets, would be compared with
/// nothing, and a lock in which the reader finds no package would pass with nothing compared: each
/// refuses the row ahead of its build, by the lock's name and the header's line. The two other
/// tables Cargo writes, `[metadata]` and `[[patch.unused]]`, add no package and pass, and so does
/// Cargo's own form with its comments and a dependency list. `HEAD`'s own lock goes through the
/// same reader and is named as `HEAD`'s.
#[test]
fn a_lock_with_an_unknown_table_or_with_no_package_refuses_the_row() {
    let Some(fixture) = Fixture::admitted() else {
        return;
    };
    let mut row = fixture.row("one");
    row.lock = Lock::Head;
    let rows = [row];
    let kept = "version = 4\n\n[[package]]\nname = \"kept\"\nversion = \"1.0.0\"\n\
                source = \"registry+https://example.invalid/index\"\nchecksum = \"aa\"\n";
    let adapt = |lock: &str| {
        let plan = format!("cat > Cargo.lock <<'LOCK'\n{lock}LOCK\n");
        fixture.plan("metadata", &plan);
    };
    let unknown = |lock: &str, line: usize, header: &str| {
        format!(
            "one: no verdict: {lock}: line {line} opens the table {header}, which is none of \
             [[package]], [metadata] and [[patch.unused]]\n"
        )
    };
    let adapted = "the lock Cargo adapts from HEAD's";
    let passed = (
        0,
        format!("one: compiles over {}{READ}\n", fixture.start),
        String::new(),
    );
    let metadata = "metadata --format-version 1\n";
    let check = pair("one");

    adapt(&format!(
        "{kept}\n[[ package ]]\nname = \"added\"\nversion = \"3.0.0\"\n"
    ));
    let spaced = unknown(adapted, 9, "[[ package ]]");
    assert_eq!(fixture.run(&rows), (NO_VERDICT, spaced, String::new()));
    adapt("version = 4\n");
    let none = format!("one: no verdict: {adapted} holds no package\n");
    assert_eq!(fixture.run(&rows), (NO_VERDICT, none, String::new()));
    assert_eq!(
        fixture.recorded("cargo.args"),
        metadata.repeat(2),
        "no build of either row"
    );

    let tuple = [[
        "kept",
        "1.0.0",
        "registry+https://example.invalid/index",
        "aa",
    ]
    .map(str::to_owned)];
    let checksums = "[metadata]\n\"checksum kept 1.0.0 (registry+https://example.invalid/index)\" \
                     = \"aa\"\n";
    let unused = "[[patch.unused]]\nname = \"unused\"\nversion = \"9.0.0\"\n";
    for table in [checksums, unused] {
        let lock = format!("{kept}\n{table}");
        adapt(&lock);
        assert_eq!(fixture.run(&rows), passed, "{table}");
        assert_eq!(packages(&lock).as_deref(), Ok(&tuple[..]), "{table}");
    }
    let own = "# This file is automatically @generated by Cargo.\n\
               # It is not intended for manual editing.\nversion = 4\n\n[[package]]\n\
               name = \"kept\"\nversion = \"1.0.0\"\n\
               source = \"registry+https://example.invalid/index\"\nchecksum = \"aa\"\n\
               dependencies = [\n \"left-out\",\n]\n";
    adapt(own);
    assert_eq!(fixture.run(&rows), passed, "Cargo's own form");
    let built = format!("{metadata}{check}").repeat(3);
    assert_eq!(
        fixture.recorded("cargo.args"),
        format!("{}{built}", metadata.repeat(2)),
        "each of the three locks is adapted once and built"
    );

    let rooted = LOCK.replacen(
        "\n\n",
        "\n\n[root]\nname = \"root\"\nversion = \"0.0.0\"\n\n",
        1,
    );
    fixture.write("Cargo.lock", &rooted);
    fixture.committed();
    let root = unknown("HEAD's Cargo.lock", 3, "[root]");
    assert_eq!(fixture.run(&rows), (NO_VERDICT, root, String::new()));
    assert_eq!(fixture.left(), (Vec::new(), 1));
}

/// The install's header digest by `HEAD`'s rule is taken a second time behind the raw digest and
/// ahead of any write of a record, so no record states the raw digest of an install that replaced
/// the one the rule took. The case calls the digest step with the three answers of `pkg-config` as
/// values and two scripts in the place of the digest scripts, `HEAD`'s and the start tree's: each
/// adds its name to one log and prints the line of its list that its count of starts names. Equal
/// takes rewrite the record, in the order rule, raw, rule; a second take that differs refuses
/// with both digests and leaves the record every byte; and with two records under two prefixes,
/// both matched, the second prefix is taken again as well.
#[test]
fn the_install_s_digest_by_head_s_rule_is_taken_again_behind_the_raw_one_and_ahead_of_any_write() {
    use super::install::{Answers, stated};

    let scratch = Scratch::new("start-form-install");
    let [top, tree] = ["top", "tree"].map(|name| scratch.0.join(name));
    let log = scratch.0.join("log");
    let script = |under: &Path, name: &str| {
        let list = scratch.0.join(format!("{name}.digests"));
        let text = format!(
            "echo {name} >> '{log}'\nsed -n \"$(grep -c '^{name}$' '{log}')p\" '{list}'\n",
            log = log.display(),
            list = list.display()
        );
        let path = under.join("native/digest.sh");
        fs::create_dir_all(path.parent().expect("a script has a directory")).unwrap();
        fs::write(path, text).unwrap();
        list
    };
    let [rule, raw] = [(&top, "rule"), (&tree, "raw")].map(|(under, name)| script(under, name));
    let records = tree.join("records");
    fs::create_dir(&records).unwrap();
    let install = Install {
        records: "records",
        script: "native/digest.sh",
    };
    let path = std::env::var_os("PATH").expect("the test process has a PATH");
    let children = children(&vec![("PATH".into(), path)]);
    let flags = ["-I/install/include".to_owned()];
    let answers = Answers {
        flags: &flags,
        includedir: "/install/include",
        prefix: "/install",
    };
    // A record whose target line gives the record's prefix `/opt/NAME`.
    let record = |name: &str, digest: &str| {
        let text = format!(
            "Target: -I/opt/{name}/include -Inative\nHeader digest: {digest}\nPatches: none\n"
        );
        fs::write(records.join(name), &text).unwrap();
        text
    };
    let held = |name: &str| fs::read_to_string(records.join(name)).unwrap();
    // One run of the digest step over the digests each script prints, in the order of its starts,
    // with the log of the starts.
    let taken = |rules: &[&String], raws: &[&String]| {
        let lines = |digests: &[&String]| -> String {
            digests.iter().map(|digest| format!("{digest}\n")).collect()
        };
        fs::write(&rule, lines(rules)).unwrap();
        fs::write(&raw, lines(raws)).unwrap();
        fs::write(&log, "").unwrap();
        let found = stated(
            &install,
            [&top, &tree],
            &children,
            &answers,
            &Interrupt::new(),
        );
        (found, fs::read_to_string(&log).unwrap())
    };
    let changed = |first: &str, second: &str| {
        format!(
            "the install's header digest by HEAD's rule read {first} and then {second}, so the \
             install changed while the tool read it"
        )
    };
    let [first, second, own, other, moved] =
        ['a', 'b', 'c', 'd', 'e'].map(|digit| digit.to_string().repeat(64));

    let stood = record("one", &first);
    let (found, starts) = taken(&[&first, &first], &[&own]);
    let notice = format!(
        "the scratch tree's record records/one states this install's raw header digest {own} in \
         the place of {first}"
    );
    assert_eq!(found, Ok(vec![notice]));
    assert_eq!(held("one"), stood.replace(&first, &own));
    assert_eq!(
        starts, "rule\nraw\nrule\n",
        "the second take stands behind the raw digest"
    );

    let stood = record("one", &first);
    let (found, _) = taken(&[&first, &second], &[&own]);
    assert_eq!(found, Err(changed(&first, &second)));
    assert_eq!(
        held("one"),
        stood,
        "no record is written ahead of the second take"
    );

    let stood = [record("one", &first), record("two", &other)];
    let (found, starts) = taken(&[&first, &other, &first, &moved], &[&own]);
    assert_eq!(
        found,
        Err(changed(&other, &moved)),
        "each matched prefix is taken again"
    );
    assert_eq!([held("one"), held("two")], stood);
    assert_eq!(starts, "rule\nrule\nraw\nrule\nrule\n");
}

/// A lay that the overlay's own checks refuse is no verdict with the lay's words, and the start
/// tree it made goes with the row's directory: a patch off its digest, a patched file off its
/// digest, and a patch of `HEAD` that is off its digest and does not apply, which the digest
/// refuses ahead of Git's own refusal, so no patch reaches the tree. A patch at its digest that
/// Git refuses in several lines is one line of the row.
#[test]
fn a_lay_that_its_checks_refuse_gets_no_verdict_and_leaves_no_tree() {
    let Some(fixture) = Fixture::admitted() else {
        return;
    };
    let held = fixture.row("one");
    let mut row = held;
    let mut patch = row.overlay.patches[0];
    patch.sha256 = leaked(hexdigest(b"another patch"));
    row.overlay.patches = Box::leak(Box::new([patch]));
    let refused = "one: no verdict: the lay failed: src/kind/volume.patch is not the patch at \
                   its digest\n";
    assert_eq!(
        fixture.run(&[row]),
        (NO_VERDICT, refused.to_owned(), String::new())
    );
    let mut patch = held.overlay.patches[0];
    patch.patched = leaked(hexdigest(b"another file"));
    row.overlay.patches = Box::leak(Box::new([patch]));
    let left = "one: no verdict: the lay failed: src/volume.rs is not the file \
                src/kind/volume.patch leaves\n";
    assert_eq!(
        fixture.run(&[row]),
        (NO_VERDICT, left.to_owned(), String::new())
    );
    fixture.write("src/kind/volume.patch", "a text that is no patch\n");
    fixture.committed();
    assert_eq!(
        fixture.run(&[held]),
        (NO_VERDICT, refused.to_owned(), String::new())
    );

    // A patch at its digest that does not apply: Git refuses it in several lines, and the row's
    // line stays one line, with each line end written escaped.
    let other = PATCH.replace(" one\n", " another\n");
    fixture.write("src/kind/volume.patch", &other);
    fixture.committed();
    let mut patch = held.overlay.patches[0];
    patch.sha256 = leaked(hexdigest(other.as_bytes()));
    row.overlay.patches = Box::leak(Box::new([patch]));
    let (exit, out, said) = fixture.run(&[row]);
    assert_eq!((exit, said.as_str()), (NO_VERDICT, ""), "{out}");
    let one = out.strip_suffix('\n').is_some_and(|line| {
        !line.contains('\n')
            && line.starts_with("one: no verdict: the lay failed: ")
            && line.contains("patch failed: src/volume.rs:1\\nerror: ")
    });
    assert!(one, "a refusal of several lines is one line: {out:?}");
    assert_eq!(fixture.recorded("cargo.args"), "", "no build starts");
    assert_eq!(fixture.left(), (Vec::new(), 1));
}

/// A path that the row declares for its lay and at which `HEAD` holds no file refuses the lay by
/// that path's name, ahead of its first write: a further laid path, which would otherwise add
/// nothing to the tree and leave the row to compile without it; a laid path that only the text of
/// another one opens, since a laid path is held by whole members; and the exchanged file's name,
/// which the lay would otherwise make from the start form and the status check then refuse with
/// no file named.
#[test]
fn a_declared_path_that_head_lacks_refuses_the_lay_by_its_name() {
    let Some(fixture) = Fixture::admitted() else {
        return;
    };
    let lacked = |path: &str| {
        format!(
            "one: no verdict: the lay failed: {path} is a path the overlay lays, and head holds \
             no file there\n"
        )
    };
    let refused = |row: Row<'_>, path: &str| {
        assert_eq!(
            fixture.run(&[row]),
            (NO_VERDICT, lacked(path), String::new()),
            "{path}"
        );
    };
    let mut further = fixture.row("one");
    further.overlay.laid = &["src/kind", "golden/tape.txt", "golden/absent.txt"];
    refused(further, "golden/absent.txt");
    let mut textual = fixture.row("one");
    textual.overlay.laid = &["src/kind", "golden/tape.txt", "src/kin"];
    refused(textual, "src/kin");
    let mut exchanged = fixture.row("one");
    exchanged.overlay.form = ["absent.rs", "form.start.rs"];
    refused(exchanged, "src/kind/absent.rs");
    assert_eq!(fixture.recorded("cargo.args"), "", "no build starts");
    assert_eq!(fixture.left(), (Vec::new(), 1));
}

/// A link among the directories above a file that a patch changes refuses the lay in the tool's
/// own words, ahead of the first file it copies: the read of such a file by its own name follows
/// a link above it, and the patch would then change a file that stands elsewhere. The case calls
/// the lay itself over a start commit of its own, which tracks a link `linked` to the directory
/// `src`, with a patch of `HEAD` whose file is `linked/volume.rs`. The lay leaves the tree behind
/// a refusal, and the case reads there that no laid file stands. A walk for the first patch
/// alone would pass the second row, whose first patch changes a file below a plain directory.
#[test]
fn a_link_above_a_patched_file_refuses_the_lay_ahead_of_its_first_write() {
    let fixture = Fixture::new();
    fixture.git(&["checkout", "--quiet", "--detach", fixture.start]);
    std::os::unix::fs::symlink("src", fixture.top.join("linked")).unwrap();
    let start = leaked(fixture.committed());
    fixture.git(&["checkout", "--quiet", "main"]);
    let text = PATCH.replace("src/volume.rs", "linked/volume.rs");
    fixture.write("src/kind/linked.patch", &text);
    let head = fixture.committed();
    let linked = Patch {
        path: "src/kind/linked.patch",
        sha256: leaked(hexdigest(text.as_bytes())),
        file: "linked/volume.rs",
        patched: leaked(hexdigest(PATCHED.as_bytes())),
    };
    let standing = fixture.row("one").overlay;
    let children = children(&fixture.caller);
    let refused = |patches: Vec<Patch<'static>>, name: &str| {
        let overlay = Overlay {
            start,
            patches: Vec::leak(patches),
            ..standing
        };
        let tree = fixture.tmp.join(name);
        let found = laid(overlay, &fixture.top, &head, &tree, &children);
        assert_eq!(
            found,
            Err("linked is a link in the start tree".to_owned()),
            "{name}"
        );
        assert!(
            tree.join("linked").is_symlink(),
            "{name}: the start tree holds the link"
        );
        for laid in LAID {
            let stands = fs::symlink_metadata(tree.join(laid)).is_ok();
            assert!(!stands, "{name}: {laid} is laid ahead of the refusal");
        }
    };
    refused(vec![linked], "one-patch");
    refused(vec![standing.patches[0], linked], "two-patches");
}

/// A scratch directory the tool cannot take is refused ahead of every row, with one line, exit 3
/// and nothing made: a `TMPDIR` that is no absolute path, which Git and the tool would read
/// against two directories; one that holds a brace, which Cargo reads as a template in the places
/// the tool names for it; and one below a directory that others can write, where another user
/// could put a Cargo or rustup configuration above the start tree. The sticky bit, under which
/// the scratch rule admits such a directory, does not admit it here, and a scratch directory
/// that its own group can write gets the same line and not the scratch rule's advice of a sticky
/// bit.
#[test]
fn a_scratch_directory_the_tool_cannot_take_is_refused_ahead_of_every_row() {
    let Some(fixture) = Fixture::admitted() else {
        return;
    };
    let rows = [fixture.row("one"), fixture.row("two")];
    let made = |name: &str, mode: u32| {
        let directory = fixture.root.join(name);
        fs::create_dir(&directory).expect("a directory is made");
        fs::set_permissions(&directory, fs::Permissions::from_mode(mode)).expect("its mode is set");
        directory
    };
    let refused = |scratch: &Path, words: &str| {
        let caller = fixture.caller_at(scratch);
        let line = format!("start-form-overlays: no verdict: {words}\n");
        let found = fixture.run_in(&rows, &caller, &Interrupt::new());
        assert_eq!(found, (NO_VERDICT, line, String::new()));
    };
    refused(Path::new("tmp"), "TMPDIR, tmp, is no absolute path");
    let braced = made("a{b}", 0o700);
    refused(
        &braced,
        &format!(
            "the scratch directory {} holds a brace, which Cargo reads as a template",
            braced.display()
        ),
    );
    let open = made("open", 0o1777);
    let below = made("open/tmp", 0o700);
    let fence = |entry: &Path| {
        format!(
            "another user owns or can write {}, and so can configure Cargo or rustup for the \
             build; set TMPDIR to a directory that only you can write, below directories that \
             only you can write",
            entry.display()
        )
    };
    refused(&below, &fence(&open));
    // A scratch directory that its group can write, with no sticky bit: the scratch rule's own
    // advice for it names the sticky bit, which the fence does not admit, so the fence's line
    // is the one the run prints.
    let shared = made("shared", 0o775);
    refused(&shared, &fence(&shared));
    for scratch in [&braced, &below, &shared] {
        assert_eq!(names_in(scratch), [""; 0], "nothing is made");
    }
    assert_eq!(fixture.recorded("cargo.args"), "", "no build starts");
    assert_eq!(fixture.left(), (Vec::new(), 1));
}

/// A Cargo configuration in effect for the start tree that sets `build.target` to another platform
/// than the host's own refuses the row ahead of the install's reads and of the build. A
/// target of the host's own builds, with no `--target` among the build's words; the
/// host is asked for only where a target is configured; a list is the host's own where it holds
/// a member and each member is, with `host-tuple` as the host's name, so a list with one other
/// member and the empty list, under which Cargo compiles no unit, are refused; and a
/// configuration or a host that does not read gives no verdict and no build. The stand-in for
/// Cargo states the host's line, and the expected trees are the working directories it recorded.
#[test]
fn a_configured_build_target_of_another_platform_refuses_the_row_ahead_of_its_build() {
    let Some(fixture) = Fixture::admitted() else {
        return;
    };
    let rows = [fixture.row("one")];
    let set = |target: &str| {
        let table = format!("{{\"build\":{{\"target\":{target}}}}}");
        fixture.plan("config", &format!("printf '%s\\n' '{table}'\n"));
    };
    // The probes of the last run, each as the stand-in recorded it: its tree and its words.
    let probes = || {
        let record = fixture.root.join("bin/cargo.probes");
        let recorded = fs::read_to_string(&record).expect("the run read the configuration");
        fs::remove_file(record).unwrap();
        let lines = recorded.lines().map(|line| {
            let (tree, words) = line.split_once(": ").expect("a probe's line");
            (tree.to_owned(), words.to_owned())
        });
        lines.collect::<Vec<_>>()
    };
    let read = "-Zunstable-options config get --format json";
    let sets = "one: no verdict: the Cargo configuration in effect for the start tree sets \
                build.target to";
    let other = format!("{sets} another platform than this host's, first-host-linux\n");
    let refused = |line: &str, context: &str| {
        let found = fixture.run(&rows);
        assert_eq!(
            found,
            (NO_VERDICT, line.to_owned(), String::new()),
            "{context}"
        );
    };
    let passed = (
        0,
        format!("one: compiles over {}{READ}\n", fixture.start),
        String::new(),
    );
    let check = pair("one");

    set("\"other-platform\"");
    refused(&other, "another platform");
    // A row that asks for an install whose records the start tree lacks: the target's refusal
    // stands ahead of the install's reads.
    let mut installed = fixture.row("one");
    installed.install = Some(Install {
        records: "records",
        script: "native/digest.sh",
    });
    let found = fixture.run(&[installed]);
    assert_eq!(found, (NO_VERDICT, other.clone(), String::new()));
    assert_eq!(fixture.recorded("cargo.args"), "", "no build starts");
    assert_eq!(fixture.left(), (Vec::new(), 1));
    probes();

    set("\"first-host-linux\"");
    assert_eq!(fixture.run(&rows), passed, "the host's own platform");
    assert_eq!(
        fixture.recorded("cargo.args"),
        check,
        "no --target is added"
    );
    let cwd = fixture.recorded("cargo.cwd");
    let tree = cwd.lines().next().expect("the build started").to_owned();
    let both = [(tree.clone(), read.to_owned()), (tree, "-vV".to_owned())];
    assert_eq!(probes(), both, "both probes run in the start tree");

    fs::remove_file(fixture.root.join("bin/cargo.config")).unwrap();
    assert_eq!(fixture.run(&rows), passed, "no target");
    let asked: Vec<String> = probes().into_iter().map(|(_, words)| words).collect();
    assert_eq!(asked, [read], "the host is not asked for");

    set("[\"first-host-linux\", \"host-tuple\"]");
    assert_eq!(fixture.run(&rows), passed, "a list of the host's own");
    set("[\"first-host-linux\", \"other-platform\"]");
    refused(&other, "a list with one other member");
    set("[]");
    let empty =
        format!("{sets} an empty list, which names no platform, so Cargo compiles no unit\n");
    refused(&empty, "a list with no member");
    probes();

    fixture.plan("config", "exit 7\n");
    let found = fixture.run(&rows);
    let tree = probes().remove(0).0;
    let unread = format!(
        "one: no verdict: cargo config get in '{tree}' exited 7; its standard error is withheld, \
         since it can quote a configuration value\n"
    );
    assert_eq!(found, (NO_VERDICT, unread, String::new()));

    set("\"first-host-linux\"");
    let unhosted = "one: no verdict: the host's platform is not read: cargo -vV";
    fixture.plan("host", "exit 5\n");
    refused(&format!("{unhosted} exited 5\n"), "a host that fails");
    fixture.plan(
        "host",
        "echo 'host: first-host-linux'\necho 'host: second-host-linux'\n",
    );
    let several = format!("{unhosted} printed 2 lines that open with \"host: \"\n");
    refused(&several, "two hosts");
    assert_eq!(
        fixture.recorded("cargo.args"),
        check.repeat(3),
        "the three rows that passed built, and no other"
    );
    assert_eq!(fixture.left(), (Vec::new(), 1));
}

/// A writer that records a signal at each write it takes, and one that refuses each write.
struct Signalling<'a>(&'a Interrupt, Vec<u8>);

impl Write for Signalling<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.record(libc::SIGTERM);
        self.1.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Refusing;

impl Write for Refusing {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::from(io::ErrorKind::StorageFull))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A recorded signal goes ahead of every other exit: one recorded while the reads ahead of every
/// row refuse the run gives 128 plus its number and not the refusal's line, and one recorded
/// while the last row's line is written gives it where every row compiled. A standard output that
/// refuses a compiling row's line gives exit 120 behind the line that names the stream, and never
/// exit 0.
#[test]
fn a_recorded_signal_and_a_refused_line_each_decide_the_exit_of_a_passing_run() {
    let Some(fixture) = Fixture::admitted() else {
        return;
    };
    let rows = [fixture.row("one")];
    let signalled = (143, "start-form-overlays: signal 15\n".to_owned());
    let interrupt = Interrupt::new();
    interrupt.record(libc::SIGTERM);
    let found = fixture.run_in(&rows, &fixture.caller_at(Path::new("tmp")), &interrupt);
    assert_eq!(found, (143, String::new(), signalled.1.clone()));

    let interrupt = Interrupt::new();
    let mut out = Signalling(&interrupt, Vec::new());
    let found = fixture.run_into(&rows, &fixture.caller, &interrupt, &mut out);
    assert_eq!(found, signalled);
    let line = format!("one: compiles over {}{READ}\n", fixture.start);
    assert_eq!(String::from_utf8(out.1).unwrap(), line);

    let found = fixture.run_into(&rows, &fixture.caller, &Interrupt::new(), &mut Refusing);
    let unwritten = "start-form-overlays: standard output takes no line\n".to_owned();
    assert_eq!(found, (UNWRITTEN, unwritten));
    assert_eq!(fixture.left(), (Vec::new(), 1));
}

/// The stand-in for a supervisor whose stop of the build does not complete: it records its
/// working directory, which is the start tree, and its process id, runs until SIGTERM and answers
/// that signal with exit 125. With no SIGTERM it ends by itself behind a minute.
const UNSTOPPED: &str = "#!/bin/sh\n\
    trap 'exit 125' TERM\n\
    pwd > \"$0.cwd\"\n\
    echo $$ > \"$0.pid\"\n\
    n=0\n\
    while [ \"$n\" -lt 1200 ]; do sleep 0.05; n=$((n + 1)); done\n";

/// An end of the supervisor that does not confirm the build's stop is said on standard error
/// behind the removal, and the exit stays the row's own. The supervisor's exit 125 gives the line
/// beside a row with no verdict and beside a broken one, so the line does not hang on the row's
/// outcome; a supervisor that SIGKILL ended gives it, so it does not hang on the code 125, and
/// the run goes on to the next row; a signal recorded during the build, which the supervisor
/// answers with 125, gives the line ahead of the signal's; and where the row's directory stays as
/// well, the two are one line. The supervisor's exits 124 and 101 give no such line. Each expected
/// tree is the working directory a stand-in recorded.
#[test]
fn a_stop_of_the_build_that_is_not_confirmed_is_said_behind_the_removal_and_keeps_the_exit() {
    let Some(fixture) = Fixture::admitted() else {
        return;
    };
    let rows = [fixture.row("one")];
    let unstopped = |tree: &str, words: &str| {
        format!(
            "start-form-overlays: {tree}: the build's stop is not confirmed ({words}), so a \
             process of it can still run and write there\n"
        )
    };
    // The start tree of a build of this run, counted from the last start of the stand-in for Cargo.
    let tree = |back: usize| {
        let cwd = fixture.recorded("cargo.cwd");
        let trees: Vec<&str> = cwd.lines().collect();
        trees[trees.len() - 1 - back].to_owned()
    };
    let unnamed = |exit: i32| {
        format!("one: no verdict: the build failed with no compiler error, Cargo's exit {exit}\n")
    };
    let exit_file = fixture.root.join("bin/tools.exit");

    fs::write(&exit_file, "125").unwrap();
    let (exit, out, said) = fixture.run(&rows);
    let line = unstopped(&tree(0), "the supervisor's exit 125");
    // Cargo's standard error is empty, so its tail is one empty line ahead of the tool's.
    assert_eq!(
        (exit, out, said),
        (NO_VERDICT, unnamed(125), format!("\n{line}")),
        "exit 125 behind a build with no error"
    );
    assert_eq!(fixture.left(), (Vec::new(), 1), "the removal is made");
    let laid = message(
        "E0599",
        "no method named ring",
        Some(("src/kind/measure.rs", 4)),
        None,
    );
    fixture.plan("one", &failing(&[laid]));
    let (exit, out, said) = fixture.run(&rows);
    let broken = "one: src/kind/measure.rs:4: error[E0599]: no method named ring\n";
    let line = unstopped(&tree(0), "the supervisor's exit 125");
    assert_eq!(
        (exit, out.as_str(), said),
        (BROKEN, broken, line),
        "exit 125 behind an error in a laid file"
    );

    // The stand-in supervisor replaces itself by the stand-in for Cargo, so a plan that ends its
    // own process by SIGKILL ends the supervisor by that signal.
    fs::remove_file(&exit_file).unwrap();
    fixture.plan("one", "kill -KILL $$\n");
    let (exit, out, said) = fixture.run(&[fixture.row("one"), fixture.row("two")]);
    let both = format!(
        "{}two: compiles over {}{READ}\n",
        unnamed(-9),
        fixture.start
    );
    let line = unstopped(&tree(4), "signal 9 ended the supervisor");
    assert_eq!(
        (exit, out, said),
        (NO_VERDICT, both, format!("\n{line}")),
        "a supervisor that a signal ended, and the row behind it"
    );

    // A directory the removal cannot empty, beside an end that confirms no stop: one line.
    fixture.plan(
        "one",
        "mkdir ../held && : > ../held/file && chmod 500 ../held\nkill -KILL $$\n",
    );
    let (exit, out, said) = fixture.run(&rows);
    let tree_of = tree(0);
    let directory = Path::new(&tree_of)
        .parent()
        .expect("a tree has a directory");
    let held = directory.join("held");
    // A process that may write everywhere, root among them, empties the directory.
    let stays = held.exists();
    if stays {
        fs::set_permissions(&held, fs::Permissions::from_mode(0o700)).unwrap();
        fs::remove_dir_all(directory).unwrap();
    }
    let line = match stays {
        true => format!(
            "start-form-overlays: {tree_of} stays: {}: PermissionDenied; the build's stop is not \
             confirmed (signal 9 ended the supervisor), so a process of it can still run and \
             write there\n",
            directory.display()
        ),
        false => unstopped(&tree_of, "signal 9 ended the supervisor"),
    };
    assert_eq!(
        (exit, out, said),
        (NO_VERDICT, unnamed(-9), format!("\n{line}")),
        "a directory that stays beside a stop that is not confirmed"
    );

    fs::write(&exit_file, "124").unwrap();
    fixture.plan("one", "");
    let limit = format!("one: no verdict: the build passed its limit of {LIMIT}\n");
    assert_eq!(
        fixture.run(&rows),
        (NO_VERDICT, limit, String::new()),
        "exit 124"
    );
    fs::remove_file(&exit_file).unwrap();
    fixture.plan(
        "one",
        "echo 'error: failed to run custom build command' >&2\nexit 101\n",
    );
    let shown = "error: failed to run custom build command\n";
    assert_eq!(
        fixture.run(&rows),
        (NO_VERDICT, unnamed(101), shown.to_owned()),
        "exit 101"
    );

    // A signal recorded while the build runs: the tool sends the supervisor SIGTERM, which this
    // stand-in answers with exit 125.
    installed(&fixture.root.join("bin/tools"), UNSTOPPED);
    let interrupt = Interrupt::new();
    let pid = fixture.root.join("bin/tools.pid");
    let found = std::thread::scope(|scope| {
        scope.spawn(|| {
            if stands_within(&pid, std::time::Duration::from_secs(60)) {
                interrupt.record(libc::SIGTERM);
            }
        });
        fixture.run_in(&rows, &fixture.caller, &interrupt)
    });
    let cwd = fixture.recorded("tools.cwd");
    let line = unstopped(cwd.trim_end(), "the supervisor's exit 125");
    let said = format!("\n{line}start-form-overlays: signal 15\n");
    assert_eq!(
        found,
        (143, String::new(), said),
        "a signal recorded during the build"
    );
    assert_eq!(fixture.left(), (Vec::new(), 1));
}

/// The stand-in for a Git that does not confirm the removal of a worktree: it answers a call
/// whose words hold `worktree remove` with two lines on standard error and exit 128, and hands
/// every other call to the host's Git, whose path takes the place of `HOST_GIT`.
const REFUSING: &str = "#!/bin/sh\n\
    case \" $* \" in *' worktree remove '*)\n\
    printf 'fatal: the removal is refused\\nfor a cause of two lines\\n' >&2\n\
    exit 128;;\n\
    esac\n\
    exec HOST_GIT \"$@\"\n";

/// A row's directory that is removed behind a removal of the worktree that Git refused is named
/// as removed, and not as a tree that stays: the line says that Git's record of the worktree may
/// remain and holds Git's words, here two lines of a stand-in's, on one line. A run that would
/// exit 0 exits 3 behind it. The row's directory is gone, and Git still lists the tree. Beside a
/// stop of the build that is not confirmed the two are one line, and the exit stays the row's
/// own. `git worktree remove --force --force TREE` in the checkout then clears the entry Git
/// lists, since Git removes its record alone where the tree is gone. Each expected tree is the
/// working directory the stand-in for Cargo recorded.
#[test]
fn a_directory_removed_behind_a_removal_git_refused_is_named_removed_and_not_as_one_that_stays() {
    let Some(fixture) = Fixture::admitted() else {
        return;
    };
    let host = host_git();
    let host = host.to_str().expect("the host's Git has a path of text");
    installed(
        &fixture.root.join("bin/git"),
        &REFUSING.replace("HOST_GIT", host),
    );
    let rows = [fixture.row("one")];
    // The start tree of the last build, as the stand-in for Cargo recorded it.
    let tree = || {
        let cwd = fixture.recorded("cargo.cwd");
        cwd.lines().last().expect("a build ran").to_owned()
    };
    let removed = |tree: &str| {
        format!(
            "start-form-overlays: {tree} is removed, but Git did not confirm the removal of its \
             worktree, so Git's record of the worktree may remain: git -C {} worktree remove \
             --force --force {tree}: fatal: the removal is refused\\nfor a cause of two lines",
            fixture.top.display()
        )
    };

    let (exit, out, said) = fixture.run(&rows);
    let first = tree();
    let passed = format!("one: compiles over {}{READ}\n", fixture.start);
    assert_eq!(
        (exit, out, said),
        (NO_VERDICT, passed, format!("{}\n", removed(&first))),
        "a row that compiles"
    );
    let listed = fixture.git(&["worktree", "list", "--porcelain"]);
    let entry = format!("worktree {first}");
    assert!(listed.lines().any(|line| line == entry), "{listed}");
    assert_eq!(
        fixture.left(),
        (Vec::new(), 2),
        "the row's directory is gone, and Git lists its tree beside the checkout"
    );

    fs::write(fixture.root.join("bin/tools.exit"), "125").unwrap();
    let laid = message(
        "E0599",
        "no method named ring",
        Some(("src/kind/measure.rs", 4)),
        None,
    );
    fixture.plan("one", &failing(&[laid]));
    let (exit, out, said) = fixture.run(&rows);
    let second = tree();
    let broken = "one: src/kind/measure.rs:4: error[E0599]: no method named ring\n";
    let joined = format!(
        "{}; the build's stop is not confirmed (the supervisor's exit 125), so a process of it \
         can still run and write there\n",
        removed(&second)
    );
    assert_eq!(
        (exit, out.as_str(), said),
        (BROKEN, broken, joined),
        "beside a stop of the build that is not confirmed"
    );

    for tree in [first.as_str(), second.as_str()] {
        fixture.git(&["worktree", "remove", "--force", "--force", tree]);
    }
    assert_eq!(
        fixture.left(),
        (Vec::new(), 1),
        "the command clears each entry"
    );
}

/// What each end of the supervisor says of the build's stop, from supplied results. A supervisor
/// that did not start ran no build, so its error names no process that can still run, where a
/// wait that failed behind a start does; the exit 125 and an end by a signal confirm no stop, and
/// every other exit confirms it. A supervisor that still runs behind the tool's SIGTERM is named
/// by its process id with what happened: the bound that ran out, or the send that failed, each
/// by words of its own.
#[test]
fn the_supervisor_s_end_confirms_the_build_s_stop_or_names_why_not() {
    use std::os::unix::process::ExitStatusExt;
    use std::process::ExitStatus;

    let exited = |code: i32| Ok(Ok(ExitStatus::from_raw(code << 8)));
    let unstarted = Err(io::Error::from(io::ErrorKind::NotFound));
    assert_eq!(unconfirmed(&unstarted), None, "a start that failed");
    let unwaited = Ok(Err(io::Error::other("the wait failed")));
    assert_eq!(
        unconfirmed(&unwaited).as_deref(),
        Some("the supervisor's wait failed: Other")
    );
    assert_eq!(
        unconfirmed(&exited(125)).as_deref(),
        Some("the supervisor's exit 125")
    );
    let killed = Ok(Ok(ExitStatus::from_raw(libc::SIGKILL)));
    assert_eq!(
        unconfirmed(&killed).as_deref(),
        Some("signal 9 ended the supervisor")
    );
    for code in [0, 101, 124, 143] {
        assert_eq!(unconfirmed(&exited(code)), None, "exit {code}");
    }
    let bound = std::time::Duration::from_secs(45);
    assert_eq!(
        unanswered(4242, &Ok(()), bound),
        "its supervisor, process 4242, did not end within 45 s of SIGTERM"
    );
    let refused = Err(io::Error::from(io::ErrorKind::PermissionDenied));
    assert_eq!(
        unanswered(4242, &refused, bound),
        "its supervisor, process 4242, was sent no SIGTERM: PermissionDenied"
    );
}

fn checkout() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The row `cell` holds each constant that the cell's recipe states for the lay by hand: the start
/// commit, the four laid paths, the two binding files, the module's line ahead of `mod
/// warm_cycle;`, and each patch and each file a patch changes at the digest the recipe checks. The
/// case reads the recipe as text, so a constant that drifts from it fails here. The row `io2` is
/// the overlay of the baseline executor's kind itself, and the table holds the two rows.
#[test]
fn the_table_s_rows_are_the_cell_as_its_recipe_states_it_and_the_kind_io2_itself() {
    let cell = &CELL.overlay;
    let path = format!("{}/start-commit-recipe.md", cell.laid[0]);
    let recipe = fs::read_to_string(checkout().join(&path)).expect("the cell's recipe reads");
    let holds = |line: String| {
        let found = recipe.lines().filter(|held| **held == line).count();
        assert!(found >= 1, "the recipe holds the line {line:?}");
    };
    holds(format!("start={}", cell.start));
    let starts: Vec<&str> = recipe
        .lines()
        .filter(|line| line.starts_with("start="))
        .collect();
    let start = format!("start={}", cell.start);
    assert!(
        starts.len() >= 2 && starts.iter().all(|line| **line == start),
        "each block of the recipe names the row's start commit: {starts:?}"
    );
    holds(format!("cell={}", cell.laid[0]));
    let measure = "crates/kestrike-tools/tests/measure";
    holds(format!("measure={measure}"));
    let golden =
        ["tape.jsonl", "samples.jsonl", "workload.json"].map(|name| format!("{measure}/{name}"));
    assert_eq!(cell.laid[1..], golden.each_ref().map(String::as_str));
    holds(
        "overlay=(\"$cell\" \"$measure/tape.jsonl\" \"$measure/samples.jsonl\" \
         \"$measure/workload.json\")"
            .to_owned(),
    );
    holds(format!("parent={}", cell.tests));
    let [form, start_form] = cell.form;
    holds(format!(
        "cp --remove-destination \"$tree/$cell/{start_form}\" \"$tree/$cell/{form}\""
    ));
    holds(format!(
        "sed -i 's/^{}$/{}\\n{}/' \"$tree/$parent\"",
        cell.beside, cell.added, cell.beside
    ));
    assert!(
        cell.ahead,
        "the module's line goes ahead of the line beside it"
    );
    let volume = "crates/kestrike/src/storage/volume";
    holds(format!("volume={volume}"));
    let names: Vec<&str> = cell.patches.iter().map(|patch| patch.path).collect();
    let patches = ["warmed.patch", "tick.patch"].map(|name| format!("{}/{name}", cell.laid[0]));
    assert_eq!(names, patches.each_ref().map(String::as_str));
    holds("git -C \"$tree\" apply \"$cell/warmed.patch\" \"$cell/tick.patch\"".to_owned());
    for patch in cell.patches {
        let [laid, file] = [
            (patch.path, cell.laid[0], "$cell"),
            (patch.file, volume, "$volume"),
        ]
        .map(|(path, under, named)| path.replacen(under, named, 1));
        holds(format!("{}  $tree/{laid}", patch.sha256));
        holds(format!("{}  $tree/{file}", patch.patched));
    }
    assert_eq!(
        (CELL.name, CELL.package, CELL.lock),
        ("cell", "kestrike", Lock::Head)
    );
    let io2 = &IO2_ROW.overlay;
    assert_eq!(
        (
            io2.start, io2.laid, io2.form, io2.tests, io2.beside, io2.added, io2.ahead
        ),
        (
            IO2.start, IO2.laid, IO2.form, IO2.tests, IO2.beside, IO2.added, IO2.ahead
        )
    );
    assert_eq!(
        (IO2_ROW.name, IO2_ROW.package, IO2_ROW.lock),
        ("io2", IO2_PACKAGE, Lock::Tracked)
    );
    assert_eq!(ROWS.map(|row| row.name), ["cell", "io2"]);
}

/// The start forms under the hardware tests that no row builds, each with the reason.
const EXCEPTED: [(&str, &str); 4] = [
    (
        "crates/kestrike/src/storage/device/spdk/hardware_tests/io2_ceiling/cell_form.start.rs",
        "its lay over the start commit of the kind io2 is stated in the decision record and made \
         by no tool",
    ),
    (
        "crates/kestrike/src/storage/device/spdk/hardware_tests/io2_duties/host_form.start.rs",
        "its lay over the start commit of the kind io2 is stated in the decision record and made \
         by no tool",
    ),
    (
        "crates/kestrike/src/storage/device/spdk/hardware_tests/io2_journal/mod.start.rs",
        "its lay over the start commit of the kind io2 is stated in the decision record and made \
         by no tool: it takes the place of the module's root there, and the case \
         the_start_form_of_the_root_names_the_ceilings_files_as_the_compiled_root_does of the \
         module's ceiling_tests holds its lines to the compiled root's",
    ),
    (
        "crates/kestrike/src/storage/device/spdk/hardware_tests/io2_journal/volume_form.start.rs",
        "its lay does not build: the journal module calls items the start tree lacks through no \
         form",
    ),
];

/// `unrowed` walks `under` below `top` and returns each file named `*start.rs`, by its path below
/// `top`, that is neither the start form of a row nor an excepted path, in ascending order.
fn unrowed(top: &Path, under: &str, rows: &[Row<'_>], excepted: &[(&str, &str)]) -> Vec<String> {
    let forms: Vec<String> = rows
        .iter()
        .map(|row| format!("{}/{}", row.overlay.module(), row.overlay.form[1]))
        .collect();
    let (mut pending, mut found) = (vec![PathBuf::from(under)], Vec::new());
    while let Some(directory) = pending.pop() {
        let listed = fs::read_dir(top.join(&directory)).expect("a directory of the walk reads");
        for entry in listed.map(|entry| entry.expect("an entry of the walk reads")) {
            let path = directory.join(entry.file_name());
            let named = path
                .to_str()
                .expect("a path of the walk is text")
                .to_owned();
            if entry.file_type().expect("an entry's type reads").is_dir() {
                pending.push(path);
            } else if named.ends_with("start.rs")
                && !forms.contains(&named)
                && !excepted.iter().any(|(path, _)| *path == named)
            {
                found.push(named);
            }
        }
    }
    found.sort();
    found
}

/// Every file named `*start.rs` under the hardware tests is the start form of a row of the table
/// or an excepted path with its reason, and each excepted path stands: a start form that gains no
/// row fails here, and so does an exception whose file is gone.
#[test]
fn each_start_form_under_the_hardware_tests_has_a_row_or_a_stated_exception() {
    let top = checkout();
    let under = "crates/kestrike/src/storage/device/spdk/hardware_tests";
    assert_eq!(unrowed(&top, under, &ROWS, &EXCEPTED), Vec::<String>::new());
    for (path, reason) in EXCEPTED {
        assert!(top.join(path).is_file(), "{path} stands");
        assert!(!reason.is_empty(), "{path} states its reason");
    }
    for row in ROWS {
        let form = format!("{}/{}", row.overlay.module(), row.overlay.form[1]);
        assert!(top.join(&form).is_file(), "{form} stands");
    }
}

/// The walk names a start form that has no row and no exception: in a scratch tree with a row's
/// start form, an excepted one and one more, it returns the one more, at any depth.
#[test]
fn the_walk_names_a_start_form_that_has_no_row_and_no_exception() {
    let scratch = Scratch::new("start-form-walk");
    let files = [
        "under/kind/form.start.rs",
        "under/kind/form.rs",
        "under/excepted/host_form.start.rs",
        "under/deep/more/binding_start.rs",
        "beside/other.start.rs",
    ];
    for file in files {
        let path = scratch.0.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "").unwrap();
    }
    let mut row = IO2_ROW;
    row.overlay.laid = &["under/kind"];
    row.overlay.form = ["form.rs", "form.start.rs"];
    let excepted = [("under/excepted/host_form.start.rs", "a stated reason")];
    let unheld = unrowed(&scratch.0, "under", &[row], &excepted);
    assert_eq!(unheld, ["under/deep/more/binding_start.rs"]);
    assert_eq!(unrowed(&scratch.0, "under", &[row], &[]).len(), 2);
}

const SIGNAL_START: &str = "KESTRIKE_START_FORM_SIGNAL_START";
const SIGNAL_ROOT: &str = "KESTRIKE_START_FORM_SIGNAL_ROOT";

/// The stand-in for the supervisor of a build that runs until it is stopped: it records its
/// process id, and the SIGTERM that ends it. With no SIGTERM it ends by itself behind a minute
/// and writes no mark, so a case whose signal did not reach it fails at its assertion and leaves
/// no process.
const RUNNING: &str = "#!/bin/sh\n\
    trap 'echo TERM > \"$0.signal\"; exit 143' TERM\n\
    echo $$ > \"$0.pid\"\n\
    n=0\n\
    while [ \"$n\" -lt 1200 ]; do sleep 0.05; n=$((n + 1)); done\n";

/// The role of a process that runs the tool's core over the fixture another process made, with
/// the tool's own signal handlers, and exits with the core's exit. It writes the tool's standard
/// error on its own, and takes the bound of the tool's wait behind a SIGTERM from the case's
/// variable, in milliseconds, where the case sets one. Its row takes `HEAD`'s lock where the
/// case's variable of the lock is set, and an install whose records stand in the directory that
/// the case's variable of the install names; for such a row the role makes three start tokens,
/// one for each query of the install, and names their places beside the image, for the processes
/// that take the role of `query_role`. It writes the tool's standard output to `role.stdout` in
/// the fixture's root.
fn signal_role() -> ! {
    let root = PathBuf::from(std::env::var_os(SIGNAL_ROOT).expect("the role is given its root"));
    let fixture = Fixture::over(root);
    install_handlers().expect("the role installs the tool's handlers");
    let image = fixture.root.join("bin/tools");
    let mut row = fixture.row("one");
    if std::env::var_os(SIGNAL_LOCK).is_some() {
        row.lock = Lock::Head;
    }
    let mut starts = Vec::new();
    if let Ok(records) = std::env::var(SIGNAL_INSTALL) {
        row.install = Some(Install {
            records: leaked(records),
            script: "native/digest.sh",
        });
        starts.extend((0..3).map(|_| Start::new(QUERY_START)));
        let places = starts.iter().map(|start| start.place().display());
        let places: String = places.map(|place| format!("{place}\n")).collect();
        fs::write(fixture.root.join("bin/tools.starts"), places).unwrap();
    }
    let rows = [row];
    let stop = std::env::var(SIGNAL_STOP).map_or(STOP, |bound| {
        std::time::Duration::from_millis(bound.parse().expect("the bound is a count"))
    });
    let run = Run {
        rows: &rows,
        top: &fixture.top,
        caller: &fixture.caller,
        image: image.as_os_str(),
        limit: LIMIT,
        interrupt: &INTERRUPT,
        stop,
    };
    let mut out = Vec::new();
    let exit = exempt(|| checked(&run, &mut out, &mut io::stderr()));
    fs::write(fixture.root.join("role.stdout"), out).expect("the role keeps the tool's lines");
    drop(starts);
    std::process::exit(i32::from(exit));
}

fn stands_within(path: &Path, limit: std::time::Duration) -> bool {
    let start = std::time::Instant::now();
    while start.elapsed() < limit {
        if path.exists() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    path.exists()
}

const SIGNAL_STOP: &str = "KESTRIKE_START_FORM_SIGNAL_STOP_MS";
const SIGNAL_LOCK: &str = "KESTRIKE_START_FORM_SIGNAL_LOCK";
const SIGNAL_INSTALL: &str = "KESTRIKE_START_FORM_SIGNAL_INSTALL";

/// The stand-in for a supervisor that takes no SIGTERM: it ignores the signal, records its
/// working directory, which is the start tree, and its process id, and ends once the file
/// `tools.release` stands beside it, or by itself behind a minute, so a case that does not
/// release it leaves no process.
const DEAF: &str = "#!/bin/sh\n\
    trap '' TERM\n\
    pwd > \"$0.cwd\"\n\
    echo $$ > \"$0.pid\"\n\
    n=0\n\
    while [ \"$n\" -lt 1200 ] && [ ! -f \"$0.release\" ]; do sleep 0.05; n=$((n + 1)); done\n";

/// The file that releases a stand-in, put on every way out of the case that holds this value.
struct Released(PathBuf);

impl Drop for Released {
    fn drop(&mut self) {
        let _ = fs::write(&self.0, "");
    }
}

/// `role_of` starts the test executable again as the case `name`, whose first lines take the role
/// of [`signal_role`] over `fixture`: through `env` with the options `signals`, with `variables`
/// beside the role's root, and with its standard error in the file `said`.
fn role_of(
    name: &str,
    fixture: &Fixture,
    signals: &[&str],
    variables: &[(&str, &str)],
    said: &Path,
) -> (std::process::Child, Start) {
    let mut role = Command::new("env");
    role.args(signals)
        .arg(std::env::current_exe().expect("the test executable is named"))
        .args([
            "--exact",
            &case_id(module_path!(), name),
            "--test-threads=1",
        ])
        .env(SIGNAL_ROOT, &fixture.root)
        .envs(variables.iter().copied())
        .env("LLVM_PROFILE_FILE", "/dev/null")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(fs::File::create(said).expect("the role's standard error has a file"));
    let start = Start::of(&mut role, SIGNAL_START);
    (role.spawn().expect("the role starts"), start)
}

/// `ended_within` waits for the role's end for `limit`. A role that still runs then is ended
/// through its handle and gives `None`, so a case fails at its assertion and leaves no role.
fn ended_within(
    role: &mut std::process::Child,
    limit: std::time::Duration,
) -> Option<std::process::ExitStatus> {
    let start = std::time::Instant::now();
    loop {
        if let Some(ended) = role.try_wait().expect("the role's state reads") {
            return Some(ended);
        }
        if start.elapsed() >= limit {
            let _ = role.kill();
            let _ = role.wait();
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// Behind a recorded signal the tool sends the supervisor SIGTERM once and looks for its end for
/// the run's bound. A supervisor that takes no SIGTERM is left as it stands: the tool's wait
/// ends at the bound, it removes nothing, names the tree with the supervisor's process id and
/// the bound on standard error, and exits with 128 plus the signal's number; a wait with no end,
/// a removal beside a build that can still write, and a SIGKILL of the supervisor, which would
/// leave the build with nothing to stop it, each fail the first row. The supervisor starts with
/// SIGTERM at its default action, so in the second row a tool that was started with that signal
/// ignored still stops its build: the stand-in, a shell that cannot trap a signal ignored at its
/// start, takes the SIGTERM and the tree goes. The file that releases the first row's stand-in
/// stands outside the scratch directory and is put on every way out; the case reads `/proc` for
/// the stand-in's process and sends no signal to an id it read from a file.
#[test]
fn a_supervisor_that_does_not_end_at_the_tool_s_sigterm_keeps_the_tree() {
    const NAME: &str = "a_supervisor_that_does_not_end_at_the_tool_s_sigterm_keeps_the_tree";
    if started_again(SIGNAL_START).is_some() {
        signal_role();
    }
    let limit = std::time::Duration::from_secs(60);
    let interrupted = |role: &mut std::process::Child, pid: &Path| {
        let started = stands_within(pid, limit);
        let sent = Command::new("kill")
            .args(["-s", "INT", &role.id().to_string()])
            .status();
        let ended = ended_within(role, limit);
        assert!(started, "the role started the build's supervisor");
        assert!(sent.is_ok_and(|sent| sent.success()), "SIGINT is sent");
        ended
    };

    let Some(fixture) = Fixture::admitted() else {
        return;
    };
    installed(&fixture.root.join("bin/tools"), DEAF);
    let released = Released(fixture.root.join("bin/tools.release"));
    let said = fixture.root.join("role.stderr");
    let defaults = ["--default-signal=INT,HUP,TERM"];
    let bound = [(SIGNAL_STOP, "2000")];
    let (mut role, start) = role_of(NAME, &fixture, &defaults, &bound, &said);
    let ended = interrupted(&mut role, &fixture.root.join("bin/tools.pid"));
    start.expect_taken();
    let ended = ended.expect("the tool's wait for the supervisor has a bound");
    assert_eq!(ended.code(), Some(130), "128 plus SIGINT's number");
    let pid = fixture.recorded("tools.pid");
    let (pid, tree) = (pid.trim_end(), fixture.recorded("tools.cwd"));
    let line = format!(
        "start-form-overlays: {} stays: the build's stop is not confirmed (its supervisor, \
         process {pid}, did not end within 2 s of SIGTERM), so a process of it can still run and \
         write there\nstart-form-overlays: signal 2\n",
        tree.trim_end()
    );
    assert_eq!(fs::read_to_string(&said).unwrap(), line);
    let (left, trees) = fixture.left();
    assert_eq!(
        (left.len(), trees),
        (1, 2),
        "the tree and the worktree stand"
    );
    let process = Path::new("/proc").join(pid);
    assert!(process.exists(), "the supervisor was sent no SIGKILL");
    drop(released);
    let start = std::time::Instant::now();
    while process.exists() && start.elapsed() < limit {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(!process.exists(), "the released stand-in ends");

    let Some(fixture) = Fixture::admitted() else {
        return;
    };
    installed(&fixture.root.join("bin/tools"), RUNNING);
    let said = fixture.root.join("role.stderr");
    let ignored = ["--ignore-signal=TERM", "--default-signal=INT,HUP"];
    let (mut role, start) = role_of(NAME, &fixture, &ignored, &bound, &said);
    let ended = interrupted(&mut role, &fixture.root.join("bin/tools.pid"));
    start.expect_taken();
    let ended = ended.expect("the role ends");
    assert_eq!(ended.code(), Some(130), "128 plus SIGINT's number");
    assert_eq!(
        fixture.recorded("tools.signal"),
        "TERM\n",
        "the supervisor of a tool that ignores SIGTERM takes the tool's SIGTERM"
    );
    // The stopped build's standard error is empty, so its tail is one empty line ahead of the
    // tool's line.
    assert_eq!(
        fs::read_to_string(&said).unwrap(),
        "\nstart-form-overlays: signal 2\n"
    );
    assert_eq!(fixture.left(), (Vec::new(), 1), "nothing is left");
}

/// A signal recorded ahead of the build ends the step in hand and starts no further one. In the
/// first row the stand-in for `cargo metadata` does not end by itself inside the case's bound:
/// SIGTERM to the tool alone ends the tool's wait for it, the tool ends that child and reaps it,
/// removes the tree and exits 143 with no build; a wait for the child with no look at the record
/// fails at the case's bound. In the second row the signal is recorded while the read of the
/// Cargo configuration runs: the lock's step behind it does not
/// start, where one look behind the last step would still run `cargo metadata`.
#[test]
fn a_signal_ahead_of_the_build_ends_the_step_in_hand_and_starts_no_further_one() {
    const NAME: &str =
        "a_signal_ahead_of_the_build_ends_the_step_in_hand_and_starts_no_further_one";
    if started_again(SIGNAL_START).is_some() {
        signal_role();
    }
    let limit = std::time::Duration::from_secs(60);
    let Some(fixture) = Fixture::admitted() else {
        return;
    };
    fixture.plan(
        "metadata",
        "echo $$ > \"$0.metadata.pid\"\nn=0\n\
         while [ \"$n\" -lt 1200 ]; do sleep 0.05; n=$((n + 1)); done\n",
    );
    let said = fixture.root.join("role.stderr");
    let defaults = ["--default-signal=INT,HUP,TERM"];
    let (mut role, start) = role_of(NAME, &fixture, &defaults, &[(SIGNAL_LOCK, "head")], &said);
    let started = stands_within(&fixture.root.join("bin/cargo.metadata.pid"), limit);
    let sent = Command::new("kill")
        .args(["-s", "TERM", &role.id().to_string()])
        .status();
    let ended = ended_within(&mut role, limit / 3);
    assert!(started, "the role started cargo metadata");
    assert!(sent.is_ok_and(|sent| sent.success()), "SIGTERM is sent");
    start.expect_taken();
    let ended = ended.expect("a recorded signal ends the wait for cargo metadata");
    assert_eq!(ended.code(), Some(143), "128 plus SIGTERM's number");
    assert_eq!(
        fixture.recorded("cargo.args"),
        "metadata --format-version 1\n",
        "no build starts"
    );
    let pid = fixture.recorded("cargo.metadata.pid");
    let process = Path::new("/proc").join(pid.trim_end());
    assert!(!process.exists(), "the tool ended the step's child");
    assert_eq!(
        fs::read_to_string(&said).unwrap(),
        "start-form-overlays: signal 15\n"
    );
    assert_eq!(fixture.left(), (Vec::new(), 1), "nothing is left");

    let Some(fixture) = Fixture::admitted() else {
        return;
    };
    let mut row = fixture.row("one");
    row.lock = Lock::Head;
    // The read of the configuration marks its start and runs until the case has recorded the
    // signal, or for a minute.
    fixture.plan(
        "config",
        ": > \"$0.reading\"\nn=0\n\
         while [ ! -f \"$0.signalled\" ] && [ \"$n\" -lt 3000 ]; do sleep 0.02; n=$((n + 1)); done\n\
         printf '{}\\n'\n",
    );
    let [reading, signalled] =
        ["cargo.reading", "cargo.signalled"].map(|name| fixture.root.join("bin").join(name));
    let interrupt = Interrupt::new();
    let found = std::thread::scope(|scope| {
        scope.spawn(|| {
            if stands_within(&reading, limit) {
                interrupt.record(libc::SIGTERM);
            }
            fs::write(&signalled, "").unwrap();
        });
        fixture.run_in(&[row], &fixture.caller, &interrupt)
    });
    let signal = "start-form-overlays: signal 15\n".to_owned();
    assert_eq!(found, (143, String::new(), signal));
    assert_eq!(
        fixture.recorded("cargo.probes").lines().count(),
        1,
        "the one read of the configuration"
    );
    assert_eq!(
        fixture.recorded("cargo.args"),
        "",
        "no further step starts behind the signal"
    );
    assert_eq!(fixture.left(), (Vec::new(), 1));
}

/// The stand-in for a Git that waits at one call: it records each call's words beside itself
/// and hands each call to the host's Git, whose path stands in the file `git.host` beside it
/// and is one argument of its `exec`. The tool starts Git as `git -C DIRECTORY SUBCOMMAND
/// WORDS`, so the subcommand is the third word and its first word the fourth. At the call whose
/// third and fourth words are the two that the file `git.at` states, it first marks the call's
/// start by the file `git.waiting` and waits until the file `git.release` stands beside it, or
/// for a minute.
const WAITING: &str = "#!/bin/sh\n\
    printf '%s\\n' \"$*\" >> \"$0.args\"\n\
    if [ \"$3 $4\" = \"$(cat \"$0.at\")\" ]; then\n\
    : > \"$0.waiting\"\n\
    n=0\n\
    while [ ! -f \"$0.release\" ] && [ \"$n\" -lt 3000 ]; do sleep 0.02; n=$((n + 1)); done\n\
    fi\n\
    exec \"$(cat \"$0.host\")\" \"$@\"\n";

/// A signal that is recorded by the end of the lay ends the row there: the run exits 143 with
/// the signal's line and no line of the row, and the tool starts no Git for the listing of the
/// laid source files and no read of Cargo's. The case records the signal while the lay's last
/// Git call runs, `hash-object`, and its wait for that call starts behind the suite's guard
/// ([`Fixture::run_signalled`]). A `built` that lists first starts that Git and waits for its
/// end ahead of its
/// read of the record. The same stand-in records the one start of the listing in a run with no
/// signal, where the row compiles.
#[test]
fn a_signal_recorded_by_the_end_of_the_lay_ends_the_row_and_starts_no_listing() {
    let Some(fixture) = Fixture::admitted() else {
        return;
    };
    fixture.waiting_git("hash-object --no-filters");
    let rows = [fixture.row("one")];
    let [waiting, release] =
        ["git.waiting", "git.release"].map(|name| fixture.root.join("bin").join(name));
    // How many starts of Git the stand-in recorded whose subcommand, with its first word, is
    // `words`: the third and the fourth word of a start.
    let starts = |words: &str| {
        let recorded = fixture.recorded("git.args");
        let held = |line: &&str| {
            let called: Vec<&str> = line.split(' ').skip(2).take(2).collect();
            called.join(" ") == words
        };
        recorded.lines().filter(held).count()
    };
    let found = fixture.run_signalled(&rows, [&waiting, &release]);
    let signal = "start-form-overlays: signal 15\n".to_owned();
    assert_eq!(found, (143, String::new(), signal));
    assert_eq!(
        starts("hash-object --no-filters"),
        1,
        "the lay ran to its last call"
    );
    assert_eq!(
        starts("ls-files --others"),
        0,
        "no listing starts behind a signal recorded by the end of the lay"
    );
    assert_eq!(
        fixture.recorded("cargo.probes"),
        "",
        "no read of Cargo's starts"
    );
    assert_eq!(fixture.recorded("cargo.args"), "", "no build starts");
    assert_eq!(fixture.left(), (Vec::new(), 1));

    fs::remove_file(fixture.root.join("bin/git.args")).unwrap();
    let passed = format!("one: compiles over {}{READ}\n", fixture.start);
    assert_eq!(
        fixture.run(&rows),
        (0, passed, String::new()),
        "with no signal"
    );
    assert_eq!(starts("ls-files --others"), 1, "the one listing of a row");
    assert_eq!(fixture.left(), (Vec::new(), 1));
}

/// The listing of the laid source files ends at a signal. The Git of the listing does not end
/// by itself inside the case's bound: SIGTERM to the tool alone, sent while that Git waits,
/// ends the tool's wait for it, and the tool ends, with its exit 143, the signal's line, no
/// line of the row, its directory and its worktree gone, and no start of Cargo behind the
/// listing. A listing that waits for its Git with no look at the record of signals fails at
/// the case's bound. The tool's core runs in a second process of the test executable, with the
/// tool's own handlers.
#[test]
fn a_signal_while_the_listing_s_git_waits_ends_the_tool_and_starts_no_cargo() {
    const NAME: &str = "a_signal_while_the_listing_s_git_waits_ends_the_tool_and_starts_no_cargo";
    if started_again(SIGNAL_START).is_some() {
        signal_role();
    }
    let limit = std::time::Duration::from_secs(60);
    let Some(fixture) = Fixture::admitted() else {
        return;
    };
    fixture.waiting_git("ls-files --others");
    let said = fixture.root.join("role.stderr");
    let defaults = ["--default-signal=INT,HUP,TERM"];
    let (mut role, start) = role_of(NAME, &fixture, &defaults, &[], &said);
    let waiting = stands_within(&fixture.root.join("bin/git.waiting"), limit);
    let sent = Command::new("kill")
        .args(["-s", "TERM", &role.id().to_string()])
        .status();
    let ended = ended_within(&mut role, limit / 3);
    assert!(waiting, "the role started the listing's Git");
    assert!(sent.is_ok_and(|sent| sent.success()), "SIGTERM is sent");
    start.expect_taken();
    let ended = ended.expect("a recorded signal ends the wait for the listing's Git");
    assert_eq!(ended.code(), Some(143), "128 plus SIGTERM's number");
    assert_eq!(
        fs::read_to_string(&said).unwrap(),
        "start-form-overlays: signal 15\n"
    );
    let out = fs::read_to_string(fixture.root.join("role.stdout")).unwrap_or_default();
    assert_eq!(out, "", "no line of the row");
    assert_eq!(
        fixture.recorded("cargo.probes"),
        "",
        "no read of Cargo's starts"
    );
    assert_eq!(fixture.recorded("cargo.args"), "", "no build starts");
    assert_eq!(fixture.left(), (Vec::new(), 1), "nothing is left");
}

const QUERY_START: &str = "KESTRIKE_START_FORM_QUERY_START";
const QUERY_WORDS: &str = "KESTRIKE_START_FORM_QUERY_WORDS";

/// The stand-in for the tool's image over a row with an install. For the word `native-install`
/// it hands the words behind the top on to the test executable, which takes the role of
/// [`query_role`] and runs the word as the tool's image does; for every other word it is the
/// stand-in for the supervisor. Two artifices carry the hand-over. The role is claimed by a start
/// token, as each role of the crate is, so the stand-in names the next of the places that the
/// tool's role made, one for each query. And the test harness writes lines of its own on standard
/// output ahead of the case, so the stand-in points that stream at the null device and keeps the
/// word's standard output as descriptor 3, which the role puts back.
const ANSWERING: &str = "#!/bin/sh\n\
    if [ \"$2\" = native-install ]; then\n\
    shift 2\n\
    n=$(($(cat \"$0.count\" 2>/dev/null || echo 0) + 1))\n\
    echo \"$n\" > \"$0.count\"\n\
    KESTRIKE_START_FORM_QUERY_START=$(sed -n \"${n}p\" \"$0.starts\")\n\
    KESTRIKE_START_FORM_QUERY_WORDS=$(printf '%s\\n' \"$@\")\n\
    export KESTRIKE_START_FORM_QUERY_START KESTRIKE_START_FORM_QUERY_WORDS\n\
    export LLVM_PROFILE_FILE=/dev/null\n\
    exec 3>&1 >/dev/null\n\
    exec \"$(cat \"$0.test\")\" --exact \"$(cat \"$0.case\")\" --test-threads=1\n\
    fi\n\
    printf '%s\\n' \"$*\" >> \"$0.args\"\n\
    shift 4\n\
    exec \"$@\"\n";

/// The stand-in for `pkg-config`: it writes each query's words and whether the variable
/// `PKG_CONFIG_SYSROOT_DIR` stands in its environment, never the environment itself, and answers
/// the three queries of the tool for an install under `/install`. It refuses the query that the
/// file `pkg-config.refused` beside it names, with one word on standard error and exit 1.
const PKG_CONFIG: &str = "#!/bin/sh\n\
    mark='marker absent'\n\
    [ -n \"${PKG_CONFIG_SYSROOT_DIR+set}\" ] && mark='marker stands'\n\
    printf '%s: %s\\n' \"$*\" \"$mark\" >> \"$0.log\"\n\
    if [ -f \"$0.refused\" ] && [ \"$*\" = \"$(cat \"$0.refused\")\" ]; then\n\
    echo refused >&2; exit 1\n\
    fi\n\
    case \"$1\" in\n\
    --cflags) echo -I/install/include;;\n\
    --variable=includedir) echo /install/include;;\n\
    --variable=prefix) echo /install;;\n\
    esac\n";

/// The role of a process that answers one query of the install as the tool's image does: it runs
/// the word `native-install` over the words the stand-in image handed it, with the reader's own
/// start of `pkg-config`, and exits with the word's exit.
fn query_role() -> ! {
    let words = std::env::var(QUERY_WORDS).expect("the role is given its words");
    let words: Vec<OsString> = words.lines().map(OsString::from).collect();
    // SAFETY: `dup2` takes two descriptors and touches no memory. Descriptor 3 is the word's
    // standard output, which the stand-in image kept open across its `exec`.
    let restored = unsafe { libc::dup2(3, 1) };
    assert_eq!(restored, 1, "the word's standard output is put back");
    let exit = exempt(|| crate::tools::native_install::run(Path::new("/"), &words));
    std::process::exit(i32::from(exit));
}

/// The three queries of the install start in the children's environment. The tool's core runs in
/// a second process of the test executable whose own environment holds `PKG_CONFIG_SYSROOT_DIR`,
/// over a row with an install, and the tool's image answers each query as the word
/// `native-install answer`, which starts `pkg-config` by the reader's own start: the stand-in for
/// `pkg-config` takes each of the three queries with that variable absent, where a reader inside
/// the tool's process, or a child started in the caller's environment, hands it on. A query that
/// `pkg-config` refuses gives the row's line with the reader's refusal as the word printed it,
/// with the word's name taken from its front once; a line by the child's exit alone, and one
/// that keeps the word's name, each fail the second row.
#[test]
fn the_install_s_queries_start_in_the_children_s_environment() {
    const NAME: &str = "the_install_s_queries_start_in_the_children_s_environment";
    if started_again(QUERY_START).is_some() {
        query_role();
    }
    if started_again(SIGNAL_START).is_some() {
        signal_role();
    }
    let limit = std::time::Duration::from_secs(60);
    let digest = "d".repeat(64);
    let queries = [
        "--cflags libdpdk spdk_nvme spdk_env_dpdk",
        "--variable=includedir libdpdk",
        "--variable=prefix libdpdk",
    ];
    for refused in [None, Some(queries[2])] {
        let Some(fixture) = Fixture::admitted() else {
            return;
        };
        // The start commit of the case: the fixture's with an install record and the digest
        // script of the start tree, whose raw digest is the one the record states. `HEAD`'s
        // script prints the same digest for its rule.
        let script = format!("echo {digest}\n");
        fixture.git(&["checkout", "--quiet", "--detach", fixture.start]);
        let record = format!("Target: -I/opt/one/include -Inative\nHeader digest: {digest}\n");
        fixture.write("records/one", &record);
        fixture.write("native/digest.sh", &script);
        let start = fixture.committed();
        fs::write(fixture.root.join("start"), &start).unwrap();
        fixture.git(&["checkout", "--quiet", "main"]);
        fixture.write("native/digest.sh", &script);
        fixture.committed();
        let bin = fixture.root.join("bin");
        installed(&bin.join("tools"), ANSWERING);
        installed(&bin.join("pkg-config"), PKG_CONFIG);
        let own = std::env::current_exe().expect("the test executable is named");
        fs::write(bin.join("tools.test"), own.as_os_str().as_encoded_bytes()).unwrap();
        fs::write(bin.join("tools.case"), case_id(module_path!(), NAME)).unwrap();
        if let Some(query) = refused {
            fs::write(bin.join("pkg-config.refused"), query).unwrap();
        }
        let said = fixture.root.join("role.stderr");
        let path = crate::environ::get(&fixture.caller, "PATH").expect("the fixture has a PATH");
        let path = path.to_str().expect("the fixture's PATH is text");
        let variables = [
            (SIGNAL_INSTALL, "records"),
            ("PKG_CONFIG_SYSROOT_DIR", "/marker"),
            ("PATH", path),
        ];
        let defaults = ["--default-signal=INT,HUP,TERM"];
        let (mut role, started) = role_of(NAME, &fixture, &defaults, &variables, &said);
        let ended = ended_within(&mut role, limit).expect("the role ends");
        started.expect_taken();
        let out = fs::read_to_string(fixture.root.join("role.stdout")).unwrap_or_default();
        let said = fs::read_to_string(&said).unwrap();
        let absent = |query: &&str| format!("{query}: marker absent\n");
        match refused {
            None => {
                let passed = format!("one: compiles over {start}{READ}\n");
                assert_eq!((ended.code(), out, said), (Some(0), passed, String::new()));
                assert_eq!(
                    fixture.recorded("pkg-config.log"),
                    queries.iter().map(absent).collect::<String>(),
                    "each query reaches pkg-config without the caller's variable"
                );
            }
            Some(query) => {
                let line = format!(
                    "one: no verdict: no native install that HEAD's rule takes at \
                     /usr/local/lib/pkgconfig: pkg-config {query} ended with status 1 (row A1 of \
                     the table of an answer in crates/kestrike-tools/src/tools/native_install/reader.rs): refused\n"
                );
                let found = (ended.code(), out, said);
                assert_eq!(found, (Some(i32::from(NO_VERDICT)), line, String::new()));
                assert_eq!(fixture.recorded("cargo.args"), "", "no build starts");
            }
        }
        assert_eq!(fixture.left(), (Vec::new(), 1));
    }
}

/// SIGINT, SIGHUP and SIGTERM, each sent while the build runs, end the build through its
/// supervisor, remove the row's directory and the worktree, and exit with 128 plus the signal's
/// number. Behind SIGKILL the kernel sends the supervisor SIGTERM, its parent-death signal, and
/// the tree stays. The stand-in answers SIGTERM by ending, so the case holds that signal's
/// delivery and no stop of a build whose supervisor does not answer it. A removal on the good way
/// out alone fails the first three, and a stand-in that no SIGTERM reaches fails all four.
#[test]
fn a_signal_ends_the_build_and_a_caught_one_removes_the_tree() {
    const NAME: &str = "a_signal_ends_the_build_and_a_caught_one_removes_the_tree";
    if started_again(SIGNAL_START).is_some() {
        signal_role();
    }
    let limit = std::time::Duration::from_secs(60);
    for (signal, number) in [("INT", 2), ("HUP", 1), ("TERM", 15), ("KILL", 9)] {
        let Some(fixture) = Fixture::admitted() else {
            return;
        };
        installed(&fixture.root.join("bin/tools"), RUNNING);
        let mut role = Command::new("env");
        role.arg("--default-signal=INT,HUP,TERM")
            .arg(std::env::current_exe().expect("the test executable is named"))
            .args([
                "--exact",
                &case_id(module_path!(), NAME),
                "--test-threads=1",
            ])
            .env(SIGNAL_ROOT, &fixture.root)
            .env("LLVM_PROFILE_FILE", "/dev/null")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        let start = Start::of(&mut role, SIGNAL_START);
        let mut role = role.spawn().expect("the role starts");
        let started = stands_within(&fixture.root.join("bin/tools.pid"), limit);
        let sent = Command::new("kill")
            .args(["-s", signal, &role.id().to_string()])
            .status();
        let ended = role.wait().expect("the role is reaped");
        assert!(started, "{signal}: the role started the build's supervisor");
        assert!(sent.is_ok_and(|sent| sent.success()), "{signal} is sent");
        start.expect_taken();
        let stopped = stands_within(&fixture.root.join("bin/tools.signal"), limit / 3);
        assert!(stopped, "{signal}: the build's supervisor took SIGTERM");
        let (left, trees) = fixture.left();
        match signal {
            "KILL" => {
                assert_eq!(ended.code(), None, "SIGKILL ended the role");
                assert_eq!((left.len(), trees), (1, 2), "SIGKILL leaves the tree");
            }
            _ => {
                assert_eq!(ended.code(), Some(128 + number), "{signal}");
                assert_eq!((left, trees), (Vec::new(), 1), "{signal} leaves nothing");
            }
        }
    }
}
