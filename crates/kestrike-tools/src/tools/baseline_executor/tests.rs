use std::ffi::OsString;
use std::fs::{self, Permissions};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;

use super::compiled::{compiled, executable, one_unit};
use super::environment::children;
use super::executor::{Run, built, configured};
use super::kind::{IO2, Kind, named};
use super::overlay::{checked, overlaid};
use super::published::published;
use crate::environ::{Environ, set};
use crate::paths::tests::{Scratch, names_in};
use crate::python::hexdigest;
use crate::restart::{Start, case_id, exempt, started_again};
use crate::stand_in::executable as installed;

const PROBE: &str = "cell::measure::built_at_the_shipped_tick";
const MEASURE: &str = "kind::measure::measure";
const VERSION: &str = "rustc 1.0.0 (0123456789 2026-01-01)";
const COMPILED: &str = "     Running `/opt/rustc --crate-name pkg --edition=2024 src/lib.rs --test -C codegen-units=1 -C opt-level=3`";
const PASSED: &str =
    "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1 filtered out; finished in 0.00s";
const TESTS: &str = "mod first;\nmod gated;\nmod last;\n";
const MODULE: [(&str, &str); 5] = [
    (
        "src/kind/deep/part.rs",
        "a file below a directory of the module\n",
    ),
    ("src/kind/form.rs", "the form for this tree's cell\n"),
    (
        "src/kind/form.start.rs",
        "the form for the start commit's cell\n",
    ),
    ("src/kind/measure.rs", "the measure case\n"),
    ("src/kind/mod.rs", "mod form;\nmod measure;\n"),
];

/// What the stand-in for Cargo does in one case: the lines it writes on its standard error, its exit,
/// and what the executable it leaves answers. The default is a build that the tool passes.
struct Stand {
    /// The compiler lines of the build's output.
    compiled: Vec<String>,
    /// How many lines name the executable.
    named: usize,
    exit: u8,
    /// The shell text the executable runs for `--list --ignored`.
    listing: String,
    /// The shell text the executable runs for the probe.
    probe: String,
}

impl Default for Stand {
    fn default() -> Self {
        Self {
            compiled: vec![COMPILED.to_owned()],
            named: 1,
            exit: 0,
            listing: format!("printf '%s\\n' '{PROBE}: test' '{MEASURE}: test'"),
            probe: format!("printf '%s\\n' 'running 1 test' '{PASSED}'"),
        }
    }
}

/// A scratch checkout of two commits with what a run of the tool is given. The first commit is the
/// start commit, which holds the file of test modules and no module of the kind. The second, `head`,
/// holds the kind's module with both forms, the module's line in the file of test modules, and a
/// change of a file outside the module, which the start tree does not take.
struct Fixture {
    _scratch: Scratch,
    /// The scratch directory with its links resolved, which holds every path below.
    root: PathBuf,
    top: PathBuf,
    tree: PathBuf,
    into: PathBuf,
    /// The caller's environment: the stand-ins' directory ahead of Git's on `PATH`, a `HOME` and a
    /// `TMPDIR` inside the scratch directory, and one variable that no child may see.
    caller: Environ,
    start: String,
    head: String,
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

impl Fixture {
    fn new() -> Self {
        let scratch = Scratch::new("baseline-executor");
        let root = fs::canonicalize(&scratch.0).expect("the scratch directory resolves");
        let [top, bin, home, tmp, into] = ["top", "bin", "home", "tmp", "into"].map(|name| {
            let made = root.join(name);
            fs::create_dir(&made).expect("a directory of the fixture is made");
            made
        });
        let mut path = OsString::from(&bin);
        path.push(":");
        path.push(host_git().parent().expect("git has a directory"));
        path.push(":/usr/bin:/bin");
        let caller: Environ = vec![
            ("UNKEPT".into(), "a variable of the caller's".into()),
            ("PATH".into(), path),
            ("HOME".into(), home.into()),
            ("TMPDIR".into(), tmp.into()),
        ];
        let mut fixture = Self {
            _scratch: scratch,
            tree: root.join("tree"),
            root,
            top,
            into,
            caller,
            start: String::new(),
            head: String::new(),
        };
        fixture.git(&["init", "--quiet", "--template=", "--initial-branch=main"]);
        fixture.write("src/tests.rs", TESTS);
        fixture.write("src/cell.rs", "the start commit's cell\n");
        fixture.start = fixture.committed();
        fixture.write(
            "src/tests.rs",
            &TESTS.replace("mod gated;\n", "mod gated;\nmod kind;\n"),
        );
        fixture.write("src/cell.rs", "this tree's cell\n");
        for (path, text) in MODULE {
            fixture.write(path, text);
        }
        fixture.head = fixture.committed();
        fixture.stand(&Stand::default());
        let rustc = format!("#!/bin/sh\necho '{VERSION}'\n");
        installed(&fixture.root.join("bin/rustc"), &rustc);
        let tools = "#!/bin/sh\nprintf '%s\\n' \"$*\" > \"$0.args\"\nshift 4\nexec \"$@\"\n";
        installed(&fixture.root.join("bin/tools"), tools);
        fixture
    }

    /// `stand` installs the stand-in for Cargo: a script that records its arguments, its environment
    /// and its working directory beside itself, leaves the executable of `stand` in the start tree,
    /// writes the lines of `stand` on its standard error and exits as `stand` says.
    fn stand(&self, stand: &Stand) {
        let built = self.built();
        let built = built.display();
        let mut lines = stand.compiled.clone();
        lines.extend((0..stand.named).map(|_| format!("  Executable `{built}`")));
        let (lines, exit) = (lines.join("\n"), stand.exit);
        let (listing, probe) = (&stand.listing, &stand.probe);
        let text = format!(
            "#!/bin/sh\n\
             printf '%s\\n' \"$*\" > \"$0.args\"\n\
             env > \"$0.env\"\n\
             pwd > \"$0.cwd\"\n\
             mkdir -p target/release/deps\n\
             cat > '{built}' <<'EXECUTABLE'\n\
             #!/bin/sh\n\
             case \"$*\" in\n\
             '--list --ignored') {listing} ;;\n\
             '--ignored --exact {PROBE}') {probe} ;;\n\
             *) exit 2 ;;\n\
             esac\n\
             EXECUTABLE\n\
             chmod 0755 '{built}'\n\
             cat >&2 <<'LINES'\n\
             {lines}\n\
             LINES\n\
             exit {exit}\n"
        );
        installed(&self.root.join("bin/cargo"), &text);
    }

    /// `run` runs the tool's core on the fixture and returns its result with what it wrote for the
    /// caller's standard error.
    fn run(&self) -> (Result<String, String>, String) {
        self.run_in(&self.caller)
    }

    fn run_in(&self, caller: &Environ) -> (Result<String, String>, String) {
        let kind = self.kind();
        let image = self.root.join("bin/tools");
        let run = Run {
            kind: &kind,
            top: &self.top,
            tree: self.tree.as_os_str(),
            into: self.into.as_os_str(),
            caller,
            image: image.as_os_str(),
        };
        let mut said = Vec::new();
        let result = built(&run, &mut said);
        let said = String::from_utf8(said).expect("the tool writes text");
        let rest = said.strip_prefix(&self.building()).map(str::to_owned);
        (result, rest.unwrap_or(said))
    }

    fn building(&self) -> String {
        format!(
            "baseline-executor: the build's lines go to {}/target/measure-build.log; it writes \
             nothing here for tens of minutes\n",
            self.tree.display()
        )
    }

    /// `unwritten` holds a refusal ahead of any write: no start tree, and nothing in the receiving
    /// directory.
    #[track_caller]
    fn unwritten(&self, refusal: &str) {
        let (result, said) = self.run();
        assert_eq!((result, said.as_str()), (Err(refusal.to_owned()), ""));
        assert!(
            fs::symlink_metadata(&self.tree).is_err(),
            "{refusal}: no start tree"
        );
        assert_eq!(
            names_in(&self.into),
            [""; 0],
            "{refusal}: nothing is received"
        );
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

    fn kind(&self) -> Kind<'_> {
        Kind {
            start: &self.start,
            module: "src/kind",
            form: ["form.rs", "form.start.rs"],
            tests: "src/tests.rs",
            behind: "mod gated;",
            added: "mod kind;",
            package: "pkg",
            probe: PROBE,
            measure: MEASURE,
            copy: "measure-kind-",
            staged: ".measure-kind.",
        }
    }

    /// The executable the stand-in for Cargo leaves in the start tree.
    fn built(&self) -> PathBuf {
        self.tree.join("target/release/deps/pkg-0123456789abcdef")
    }

    fn copy(&self) -> PathBuf {
        let name = format!("measure-kind-{}-{}", self.start, self.head);
        self.into.join(name)
    }

    /// What the stand-in for Cargo recorded of its start under `ending`: `args`, `env` or `cwd`.
    fn recorded(&self, ending: &str) -> String {
        let path = self.root.join(format!("bin/cargo.{ending}"));
        fs::read_to_string(path).expect("the stand-in for Cargo recorded its start")
    }
}

#[test]
fn a_pass_publishes_the_built_executable_and_prints_its_path_digest_unit_count_and_compiler() {
    let fixture = Fixture::new();
    let (result, said) = fixture.run();
    let copy = fixture.copy();
    let bytes = fs::read(fixture.built()).expect("the stand-in left an executable");
    let line = format!(
        "{} sha256 {} codegen-units=1 {VERSION}",
        copy.display(),
        hexdigest(&bytes)
    );
    assert_eq!((result, said.as_str()), (Ok(line), ""));
    assert_eq!(
        fs::read(&copy).unwrap(),
        bytes,
        "the copy is the executable"
    );
    let mode = fs::metadata(&copy).unwrap().permissions().mode() & 0o7777;
    assert_eq!(mode, 0o755, "the copy's mode");
    let name = copy.file_name().unwrap().to_string_lossy().into_owned();
    assert_eq!(names_in(&fixture.into), [name], "no staged file stays");

    let tree = |path: &str| fs::read_to_string(fixture.tree.join(path)).unwrap();
    let declared = TESTS.replace("mod gated;\n", "mod gated;\nmod kind;\n");
    assert_eq!(tree("src/tests.rs"), declared, "the one added line");
    assert_eq!(tree("src/cell.rs"), "the start commit's cell\n");
    for (path, text) in MODULE {
        let laid = match path {
            "src/kind/form.rs" => "the form for the start commit's cell\n",
            _ => text,
        };
        assert_eq!(tree(path), laid, "{path}");
    }
    let probed = tree("target/measure-probe.log");
    assert_eq!(probed, format!("running 1 test\n{PASSED}\n"));
    assert!(tree("target/measure-build.log").contains(COMPILED));
}

#[test]
fn the_build_starts_under_the_supervisor_with_the_tick_at_shipped_and_six_variables_of_the_caller()
{
    let fixture = Fixture::new();
    let mut caller = fixture.caller.clone();
    for name in [
        "CARGO_HOME",
        "RUSTUP_HOME",
        "SPDK_PKG_CONFIG_PATH",
        "CC",
        "LC_ALL",
        "LANG",
        "GIT_CEILING_DIRECTORIES",
    ] {
        set(&mut caller, name, "the caller's".into());
    }
    let (result, _) = fixture.run_in(&caller);
    assert!(result.is_ok(), "{result:?}");
    let words = "test --locked --release -p pkg --lib --no-run -v\n";
    assert_eq!(fixture.recorded("args"), words);
    let supervised = fs::read_to_string(fixture.root.join("bin/tools.args")).unwrap();
    let supervisor = format!(
        "{} lane-supervise --drain 6h cargo {words}",
        fixture.top.display()
    );
    assert_eq!(
        supervised, supervisor,
        "the words the tools binary is given"
    );
    assert_eq!(
        fixture.recorded("cwd"),
        format!("{}\n", fixture.tree.display())
    );
    let recorded = fixture.recorded("env");
    let mut held: Vec<&str> = recorded
        .lines()
        .filter(|line| {
            !["PWD=", "OLDPWD=", "SHLVL=", "_="]
                .iter()
                .any(|own| line.starts_with(own))
        })
        .collect();
    held.sort_unstable();
    let kept = |name: &str| {
        let value = crate::environ::get(&caller, name).expect("the caller holds the variable");
        format!("{name}={}", value.to_str().unwrap())
    };
    let mut expected = vec![
        "GIT_ATTR_NOSYSTEM=1".to_owned(),
        "GIT_CONFIG_COUNT=3".to_owned(),
        "GIT_CONFIG_GLOBAL=/dev/null".to_owned(),
        "GIT_CONFIG_KEY_0=core.attributesFile".to_owned(),
        "GIT_CONFIG_KEY_1=core.hooksPath".to_owned(),
        "GIT_CONFIG_KEY_2=core.excludesFile".to_owned(),
        "GIT_CONFIG_NOSYSTEM=1".to_owned(),
        "GIT_CONFIG_VALUE_0=/dev/null".to_owned(),
        "GIT_CONFIG_VALUE_1=/dev/null".to_owned(),
        "GIT_CONFIG_VALUE_2=/dev/null".to_owned(),
        "GIT_NO_REPLACE_OBJECTS=1".to_owned(),
        "GIT_OPTIONAL_LOCKS=0".to_owned(),
        kept("CARGO_HOME"),
        kept("HOME"),
        "KESTRIKE_MEASURE_INSTALL_RUN=shipped".to_owned(),
        "LANG=C.UTF-8".to_owned(),
        kept("PATH"),
        kept("RUSTUP_HOME"),
        kept("SPDK_PKG_CONFIG_PATH"),
        kept("TMPDIR"),
    ];
    expected.sort_unstable();
    assert_eq!(held, expected, "the shell's own variables apart");
}

#[test]
fn a_caller_with_no_scratch_directory_gives_its_children_the_shared_one() {
    let mut caller: Environ = vec![("PATH".into(), "/usr/bin".into())];
    let named = |environ: &Environ| -> Vec<String> {
        let pair = |(name, value): &(OsString, OsString)| {
            format!("{}={}", name.to_string_lossy(), value.to_string_lossy())
        };
        environ.iter().map(pair).collect()
    };
    let with = |scratch: &'static str| {
        vec![
            "PATH=/usr/bin",
            scratch,
            "LANG=C.UTF-8",
            "GIT_NO_REPLACE_OBJECTS=1",
            "GIT_OPTIONAL_LOCKS=0",
            "GIT_CONFIG_NOSYSTEM=1",
            "GIT_CONFIG_GLOBAL=/dev/null",
            "GIT_ATTR_NOSYSTEM=1",
            "GIT_CONFIG_COUNT=3",
            "GIT_CONFIG_KEY_0=core.attributesFile",
            "GIT_CONFIG_VALUE_0=/dev/null",
            "GIT_CONFIG_KEY_1=core.hooksPath",
            "GIT_CONFIG_VALUE_1=/dev/null",
            "GIT_CONFIG_KEY_2=core.excludesFile",
            "GIT_CONFIG_VALUE_2=/dev/null",
        ]
    };
    assert_eq!(named(&children(&caller)), with("TMPDIR=/tmp"));
    set(&mut caller, "TMPDIR", "".into());
    assert_eq!(named(&children(&caller)), with("TMPDIR=/tmp"));
    set(&mut caller, "TMPDIR", "/var/tmp".into());
    assert_eq!(named(&children(&caller)), with("TMPDIR=/var/tmp"));
}

/// Each refusal the tool makes ahead of its first write: of its two paths, of the copy's name and of
/// the checkout. None leaves a start tree or an entry in the receiving directory.
#[test]
fn a_tree_or_an_into_the_tool_cannot_take_is_refused_ahead_of_any_write() {
    let mut fixture = Fixture::new();
    let (tree, into) = (fixture.tree.clone(), fixture.into.clone());

    for (tree, into) in [("", into.to_str().unwrap()), (tree.to_str().unwrap(), "")] {
        (fixture.tree, fixture.into) = (tree.into(), into.into());
        let (result, said) = fixture.run();
        let refusal = "tree and into are not both set".to_owned();
        assert_eq!((result, said.as_str()), (Err(refusal), ""));
    }
    for (tree, into) in [
        ("tree", into.to_str().unwrap()),
        (tree.to_str().unwrap(), "into"),
    ] {
        (fixture.tree, fixture.into) = (tree.into(), into.into());
        let (result, said) = fixture.run();
        let refusal = "tree and into are not both absolute paths".to_owned();
        assert_eq!((result, said.as_str()), (Err(refusal), ""));
    }
    (fixture.tree, fixture.into) = (tree.clone(), into.clone());

    let standing = fixture.root.join("standing");
    fixture.tree = standing.clone();
    fs::write(&standing, "a file at the start tree's name\n").unwrap();
    let (result, _) = fixture.run();
    assert_eq!(result, Err(format!("{} stands", standing.display())));
    fs::remove_file(&standing).unwrap();
    symlink("nowhere", &standing).unwrap();
    let (result, _) = fixture.run();
    assert_eq!(
        result,
        Err(format!("{} stands", standing.display())),
        "a link that leads nowhere"
    );
    assert!(
        fs::symlink_metadata(&standing)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(names_in(&into), [""; 0]);
    // A path that leads through a regular file: its lookup fails otherwise than as absent, so the
    // path is not shown to name no entry and is refused by itself, ahead of every write.
    let regular = fixture.root.join("regular");
    fs::write(&regular, "a regular file\n").unwrap();
    fixture.tree = regular.join("tree");
    let unread = format!("{}: NotADirectory", fixture.tree.display());
    let (result, said) = fixture.run();
    assert_eq!(
        (result, said.as_str()),
        (Err(unread), ""),
        "a tree's path through a regular file"
    );
    assert_eq!(names_in(&into), [""; 0]);
    fixture.tree = tree;

    for absent in [
        fixture.root.join("absent"),
        fixture.top.join("src/tests.rs"),
    ] {
        fixture.into = absent.clone();
        let (result, _) = fixture.run();
        assert_eq!(result, Err(format!("{} is no directory", absent.display())));
        assert!(
            fs::symlink_metadata(&fixture.tree).is_err(),
            "no start tree"
        );
    }
    for name in ["with space", "quoted'", "new\nline", "tilde~", "déjà"] {
        fixture.into = fixture.root.join(name);
        fs::create_dir(&fixture.into).unwrap();
        let outside = "holds a character outside A-Z a-z 0-9 / . _ -";
        fixture.unwritten(&format!("{} {outside}", fixture.into.display()));
    }
}

#[test]
fn a_standing_copy_or_a_checkout_that_is_not_clean_or_no_root_is_refused_ahead_of_any_write() {
    let mut fixture = Fixture::new();
    let copy = fixture.copy();
    let stands = format!("{} stands", copy.display());
    fs::write(&copy, "an earlier build's copy\n").unwrap();
    let (result, said) = fixture.run();
    assert_eq!((result, said.as_str()), (Err(stands.clone()), ""));
    assert_eq!(
        fs::read_to_string(&copy).unwrap(),
        "an earlier build's copy\n"
    );
    fs::remove_file(&copy).unwrap();
    symlink("nowhere", &copy).unwrap();
    let (result, _) = fixture.run();
    assert_eq!(result, Err(stands), "a link that leads nowhere");
    assert!(
        fs::symlink_metadata(&fixture.tree).is_err(),
        "no start tree"
    );
    fs::remove_file(&copy).unwrap();
    // The copy's name is read by the same lookup: a name that leads through a regular file is not
    // shown to be absent, and an absent name is.
    fs::write(&copy, "a file at the copy's name\n").unwrap();
    let below = copy.join("below");
    assert_eq!(
        super::executor::stands(&below),
        Err(format!("{}: NotADirectory", below.display())),
        "a name through a regular file"
    );
    fs::remove_file(&copy).unwrap();
    assert_eq!(super::executor::stands(&copy), Ok(false), "an absent name");

    let unclean = format!("the checkout of {} is not clean", fixture.head);
    fixture.write("untracked.rs", "a file Git does not track\n");
    fixture.unwritten(&unclean);
    fs::remove_file(fixture.top.join("untracked.rs")).unwrap();
    fixture.write("src/cell.rs", "a change outside a commit\n");
    fixture.unwritten(&unclean);
    fixture.git(&["checkout", "--quiet", "--", "src/cell.rs"]);

    // A directory of the checkout that the status read can search and cannot list: Git warns, lists
    // nothing of it and exits with success, so the status is not the whole checkout's.
    let unlisted = fixture.top.join("unlisted");
    fs::create_dir(&unlisted).unwrap();
    fs::write(
        unlisted.join("untracked.rs"),
        "a file the status cannot list\n",
    )
    .unwrap();
    fs::set_permissions(&unlisted, Permissions::from_mode(0o111)).unwrap();
    let listable = fs::read_dir(&unlisted).is_ok();
    let (warned, said) = fixture.run();
    fs::set_permissions(&unlisted, Permissions::from_mode(0o755)).unwrap();
    fs::remove_dir_all(&unlisted).unwrap();
    assert_eq!(said, "");
    // A process that lists every directory, root among them, meets no warning and lists the file.
    match listable {
        true => assert_eq!(warned, Err(unclean.clone()), "a listed file more"),
        false => {
            let warning = warned.expect_err("a status of the checkout that warns is refused");
            let named = warning.contains("status") && warning.contains("unlisted");
            assert!(named && warning != unclean, "{warning}");
        }
    }
    assert!(
        fs::symlink_metadata(&fixture.tree).is_err(),
        "no start tree"
    );
    assert_eq!(names_in(&fixture.into), [""; 0], "nothing is received");

    let top = fixture.top.clone();
    for below in [top.join("src"), fixture.root.join("home")] {
        fixture.top = below.clone();
        fixture.unwritten(&format!("{} is no checkout's root", below.display()));
    }
}

#[test]
fn a_build_variable_or_a_variable_git_lists_as_local_is_refused_ahead_of_any_write() {
    let fixture = Fixture::new();
    let refused = [
        "KESTRIKE_MEASURE_INSTALL_RUN",
        "RUSTFLAGS",
        "CARGO_ENCODED_RUSTFLAGS",
        "CARGO_BUILD_RUSTFLAGS",
        "CARGO_INCREMENTAL",
        "CARGO_BUILD_INCREMENTAL",
        "CARGO_BUILD_TARGET",
        "CARGO_TARGET_DIR",
        "CARGO_BUILD_TARGET_DIR",
        "CARGO_BUILD_BUILD_DIR",
        "RUSTC",
        "RUSTC_WRAPPER",
        "RUSTC_WORKSPACE_WRAPPER",
        "CARGO_BUILD_RUSTC",
        "CARGO_BUILD_RUSTC_WRAPPER",
        "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER",
        "RUSTUP_TOOLCHAIN",
        "CARGO_PROFILE_",
        "CARGO_PROFILE_RELEASE_CODEGEN_UNITS",
        "CARGO_TARGET__RUSTFLAGS",
        "CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUSTFLAGS",
        "CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER",
        "CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUNNER",
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_NO_REPLACE_OBJECTS",
        "GIT_CONFIG_COUNT",
    ];
    for name in refused {
        let mut caller = fixture.caller.clone();
        set(&mut caller, name, "".into());
        let (result, said) = fixture.run_in(&caller);
        let refusal = format!("the environment holds {name}");
        assert_eq!((result, said.as_str()), (Err(refusal), ""));
        assert!(
            fs::symlink_metadata(&fixture.tree).is_err(),
            "{name}: no start tree"
        );
        assert_eq!(names_in(&fixture.into), [""; 0], "{name}");
    }
    let mut caller = fixture.caller.clone();
    for name in [
        "CARGO_TARGET_RUSTFLAGS",
        "CARGO_HOME",
        "CARGO_BUILD_JOBS",
        "RUSTDOC",
        "GIT_EDITOR",
    ] {
        set(
            &mut caller,
            name,
            "a variable the tool does not refuse".into(),
        );
    }
    let (result, _) = fixture.run_in(&caller);
    assert!(result.is_ok(), "{result:?}");

    let mut caller = fixture.caller.clone();
    set(&mut caller, "PATH", fixture.root.join("bin").into());
    let fixture = Fixture::new();
    let (result, _) = fixture.run_in(&caller);
    let unlisted = "git's local variables cannot be listed".to_owned();
    assert_eq!(result, Err(unlisted), "a PATH that holds no Git");
    assert!(
        fs::symlink_metadata(&fixture.tree).is_err(),
        "no start tree"
    );
}

/// `git_printing` installs a stand-in for Git ahead of the host's on the children's `PATH`: it
/// records the arguments of each start beside itself, runs the shell text `version` for
/// `git version`, and hands every other command to the host's Git, the listing of Git's local
/// variables among them.
fn git_printing(fixture: &Fixture, version: &str) {
    let host = host_git();
    let host = host.display();
    let text = format!(
        "#!/bin/sh\n\
         printf '%s\\n' \"$*\" >> \"$0.starts\"\n\
         case \"$1\" in\n\
         version) {version} ;;\n\
         *) exec '{host}' \"$@\" ;;\n\
         esac\n"
    );
    installed(&fixture.root.join("bin/git"), &text);
}

/// The tool reads the release of the Git its children start, behind its refusals of the caller's
/// variables and ahead of its first read of the repository, and refuses a Git older than 2.32, the
/// first release that reads every setting of the children's environment, and a Git whose version it
/// cannot read. Under a stand-in that prints 2.31 the run is refused with no start tree made and
/// nothing received, and the stand-in was started for the listing of Git's local variables and for
/// its version alone. The bound itself passes: under a stand-in that prints 2.32 the run reads the
/// checkout's root next and ends as a pass.
#[test]
fn a_git_older_than_2_32_or_of_no_version_the_tool_can_read_is_refused_ahead_of_the_root_read() {
    let older = |release: &str| {
        format!(
            "git {release} is older than 2.32, the first release that reads every setting the tool keeps its Git children apart by"
        )
    };
    let unread = "git's version cannot be read".to_owned();
    let fixture = Fixture::new();
    let starts = fixture.root.join("bin/git.starts");
    for (version, refusal) in [
        ("echo 'git version 2.31.8'", older("2.31")),
        ("echo 'git version 2.31'", older("2.31")),
        ("echo 'git version 2.9.0'", older("2.9")),
        ("echo 'git version 1.99.0 (a vendor build)'", older("1.99")),
        ("echo 'git version two'", unread.clone()),
        ("echo 'git version 2'", unread.clone()),
        ("echo 'git version 2.x'", unread.clone()),
        ("echo 'git version .32'", unread.clone()),
        ("echo 'git version -2.40'", unread.clone()),
        ("echo 'version 2.40.0'", unread.clone()),
        ("echo '2.40.0'", unread.clone()),
        ("true", unread.clone()),
        ("echo 'git version 2.40.0'; exit 1", unread.clone()),
    ] {
        git_printing(&fixture, version);
        let _ = fs::remove_file(&starts);
        fixture.unwritten(&refusal);
        let started = fs::read_to_string(&starts).expect("the stand-in recorded its starts");
        assert_eq!(
            started, "rev-parse --local-env-vars\nversion\n",
            "{version}: no read of the repository"
        );
    }
    for version in [
        "echo 'git version 2.32.0'",
        "echo 'git version 2.32'",
        "echo 'git version 2.33.1.windows.1'",
        "echo 'git version 2.47.1 (a vendor build)'",
        "echo 'git version 3.0.0'",
    ] {
        let fixture = Fixture::new();
        git_printing(&fixture, version);
        let (result, _) = fixture.run();
        assert!(result.is_ok(), "{version}: {result:?}");
        let started = fs::read_to_string(fixture.root.join("bin/git.starts")).unwrap();
        let root = format!(
            "rev-parse --local-env-vars\nversion\n-C {} rev-parse --show-toplevel\n",
            fixture.top.display()
        );
        assert!(started.starts_with(&root), "{version}: {started}");
    }
}

/// The four checks of the overlay, each over a start tree that the tool laid and the case then
/// changed by hand.
#[test]
fn a_start_tree_that_is_not_the_start_commit_with_the_overlay_is_refused_by_its_check() {
    let fixture = Fixture::new();
    let (result, _) = fixture.run();
    assert!(result.is_ok(), "{result:?}");
    let environ = children(&fixture.caller);
    let checked_as =
        |kind: &Kind<'_>| checked(kind, &fixture.top, &fixture.head, &fixture.tree, &environ);
    let refused = |refusal: &str| Err(refusal.to_owned());
    let in_tree = |path: &str| fixture.tree.join(path);
    fs::remove_dir_all(in_tree("target")).unwrap();
    assert_eq!(
        checked_as(&fixture.kind()),
        Ok(()),
        "the tree as the tool laid it"
    );

    let short = Kind {
        start: &fixture.start[..12],
        ..fixture.kind()
    };
    assert_eq!(
        checked_as(&short),
        refused("the start tree is at another commit")
    );
    let head = Kind {
        start: &fixture.head,
        ..fixture.kind()
    };
    assert_eq!(
        checked_as(&head),
        refused("the start tree is at another commit")
    );

    let one_line = "the tests' file gained another change than the one line";
    let declared = TESTS.replace("mod gated;\n", "mod gated;\nmod kind;\n");
    for changed in [
        TESTS.to_owned(),
        format!("{declared}mod kind;\n"),
        declared.replace("mod first;\n", ""),
        declared.replace("mod last;\n", "mod final;\n"),
    ] {
        fs::write(in_tree("src/tests.rs"), changed).unwrap();
        assert_eq!(checked_as(&fixture.kind()), refused(one_line));
    }
    fs::write(in_tree("src/tests.rs"), &declared).unwrap();
    fs::write(in_tree("src/cell.rs"), "a second changed file\n").unwrap();
    assert_eq!(checked_as(&fixture.kind()), refused(one_line));
    fs::write(in_tree("src/cell.rs"), "the start commit's cell\n").unwrap();

    let other = declared.replace("mod kind;\n", "mod other;\n");
    fs::write(in_tree("src/tests.rs"), other).unwrap();
    let not_the_module_s = refused("the added line is not the module's");
    assert_eq!(checked_as(&fixture.kind()), not_the_module_s);
    fs::write(in_tree("src/tests.rs"), &declared).unwrap();

    let status = refused("the start tree's status is not the overlay's");
    fs::write(in_tree("src/kind/more.rs"), "a file head does not hold\n").unwrap();
    assert_eq!(checked_as(&fixture.kind()), status, "a file more");
    fs::remove_file(in_tree("src/kind/more.rs")).unwrap();
    fs::write(in_tree("beside.rs"), "a file outside the module\n").unwrap();
    assert_eq!(
        checked_as(&fixture.kind()),
        status,
        "a file outside the module"
    );
    fs::remove_file(in_tree("beside.rs")).unwrap();
    // An exclude rule of the checkout covers the directory of Cargo's configuration. A file there is
    // one Cargo would read in the start tree, and a status read without its ignored entries passes
    // it by: the check's read lists it, and the tree is refused as for the untracked file.
    let info = fixture.top.join(".git/info");
    fs::create_dir_all(&info).unwrap();
    fs::write(info.join("exclude"), ".cargo/\n").unwrap();
    fs::create_dir(in_tree(".cargo")).unwrap();
    let flags = "[build]\nrustflags = [\"-C\", \"codegen-units=16\"]\n";
    fs::write(in_tree(".cargo/config.toml"), flags).unwrap();
    let tree = fixture.tree.to_str().expect("the tree's path is UTF-8");
    let unlisted = fixture.git(&["-C", tree, "status", "--porcelain", "--untracked-files=all"]);
    assert_eq!(
        unlisted,
        " M src/tests.rs\n?? src/kind/deep/part.rs\n?? src/kind/form.rs\n?? src/kind/form.start.rs\n?? src/kind/measure.rs\n?? src/kind/mod.rs\n",
        "the premise: a status without its ignored entries does not list the file"
    );
    assert_eq!(
        checked_as(&fixture.kind()),
        status,
        "an ignored file that Cargo would read"
    );
    fs::remove_dir_all(in_tree(".cargo")).unwrap();
    assert_eq!(
        checked_as(&fixture.kind()),
        Ok(()),
        "the rule alone refuses nothing"
    );
    fs::remove_file(in_tree("src/kind/deep/part.rs")).unwrap();
    assert_eq!(checked_as(&fixture.kind()), status, "a file less");
    fs::write(in_tree("src/kind/deep/part.rs"), MODULE[0].1).unwrap();
    assert_eq!(checked_as(&fixture.kind()), Ok(()), "the tree put back");

    // A directory that the status read can search and cannot list: Git warns, lists nothing of it and
    // exits with success, and a file there that Cargo would read is in no line of the status.
    let unlisted = in_tree("unlisted");
    fs::create_dir(&unlisted).unwrap();
    fs::write(unlisted.join("extra.rs"), "a file the status cannot list\n").unwrap();
    fs::set_permissions(&unlisted, Permissions::from_mode(0o111)).unwrap();
    let listable = fs::read_dir(&unlisted).is_ok();
    let readable = fs::read_to_string(unlisted.join("extra.rs")).is_ok();
    let warned = checked_as(&fixture.kind());
    fs::set_permissions(&unlisted, Permissions::from_mode(0o755)).unwrap();
    fs::remove_dir_all(&unlisted).unwrap();
    assert!(readable, "the file in the directory is read by its name");
    // A process that lists every directory, root among them, meets no warning and lists the file.
    match listable {
        true => assert_eq!(warned, status, "a listed file more"),
        false => {
            let warning = warned.expect_err("a status that warns is refused");
            let named = warning.contains("status") && warning.contains("unlisted");
            assert!(named && warning != status.clone().unwrap_err(), "{warning}");
        }
    }
    assert_eq!(checked_as(&fixture.kind()), Ok(()), "the directory removed");

    fs::write(in_tree("src/kind/measure.rs"), "another measure case\n").unwrap();
    let blob = "src/kind/measure.rs is not head's blob of src/kind/measure.rs";
    assert_eq!(checked_as(&fixture.kind()), refused(blob));
    fs::write(in_tree("src/kind/measure.rs"), "the measure case\n").unwrap();
    fs::write(
        in_tree("src/kind/form.rs"),
        "the form for this tree's cell\n",
    )
    .unwrap();
    let form = "src/kind/form.rs is not head's blob of src/kind/form.start.rs";
    assert_eq!(
        checked_as(&fixture.kind()),
        refused(form),
        "head's own form"
    );
}

/// The fourth check reads the type of each file's entry with no link followed, ahead of the hash
/// read, which follows a link, and behind the status read, which lists a link at a file's path as
/// it lists a file. The same name holds the same bytes in both: as the regular file the tool laid
/// the tree passes, and as a link whose target, outside the tree, holds those bytes it is refused.
#[test]
fn a_link_at_an_overlay_path_whose_target_holds_head_s_bytes_is_refused_by_the_check() {
    let fixture = Fixture::new();
    let (result, _) = fixture.run();
    assert!(result.is_ok(), "{result:?}");
    let environ = children(&fixture.caller);
    let checked = || {
        checked(
            &fixture.kind(),
            &fixture.top,
            &fixture.head,
            &fixture.tree,
            &environ,
        )
    };
    fs::remove_dir_all(fixture.tree.join("target")).unwrap();
    let laid = fixture.tree.join("src/kind/measure.rs");
    let bytes = fs::read(&laid).unwrap();
    assert!(fs::symlink_metadata(&laid).unwrap().is_file());
    assert_eq!(checked(), Ok(()), "a regular file at the overlay path");

    let outside = fixture.root.join("outside-measure.rs");
    fs::write(&outside, &bytes).unwrap();
    fs::remove_file(&laid).unwrap();
    symlink(&outside, &laid).unwrap();
    assert_eq!(
        fs::read(&laid).unwrap(),
        bytes,
        "the same bytes by the name"
    );
    let link = "src/kind/measure.rs is no regular file of the start tree".to_owned();
    assert_eq!(checked(), Err(link), "a link at the overlay path");

    fs::remove_file(&laid).unwrap();
    fs::write(&laid, &bytes).unwrap();
    assert_eq!(checked(), Ok(()), "the regular file put back");
}

/// A scratch checkout with a start tree that Git made and nothing laid over it: a worktree at the
/// start commit, added in the children's environment, for a case that prepares the tree and then
/// calls the overlay's writing part on it.
fn with_start_tree() -> Fixture {
    let fixture = Fixture::new();
    let tree = fixture.tree.to_str().expect("the tree's path is UTF-8");
    fixture.git(&[
        "worktree",
        "add",
        "--quiet",
        "--detach",
        tree,
        &fixture.start,
    ]);
    fixture
}

/// The overlay's writing part over the fixture's start tree, in the children's environment.
fn overlaid_in(fixture: &Fixture) -> Result<(), String> {
    let environ = children(&fixture.caller);
    overlaid(
        &fixture.kind(),
        &fixture.top,
        &fixture.head,
        &fixture.tree,
        &environ,
    )
}

/// Behind the worktree's making and ahead of its first write the overlay refuses a start tree in
/// which a write would leave the tree or change an entry it did not make, each entry read with no
/// link followed. Over a tree as Git made it the writing part passes. A link at the module's path
/// that leads to a directory outside the tree is refused, and a file there under the name of a file
/// of the module keeps its bytes and its mode; a directory and a file at that path are refused as
/// well. A directory above the module that is a link is refused, and no module directory is made
/// behind it. A file of test modules that is a link is refused, and its target keeps its bytes. A
/// file of test modules with a second name outside the tree is refused, and that name keeps its
/// bytes. A tree's root that is a link is refused, and the directory it leads to gains no entry. A
/// directory above the module that cannot be read is refused by its own path, ahead of the
/// module's.
#[test]
fn a_link_on_a_path_the_overlay_writes_is_refused_ahead_of_its_first_write() {
    let fixture = with_start_tree();
    assert_eq!(overlaid_in(&fixture), Ok(()), "a tree as Git made it");
    assert!(fixture.tree.join("src/kind/deep/part.rs").is_file());

    let fixture = with_start_tree();
    let outside = fixture.root.join("outside");
    fs::create_dir(&outside).unwrap();
    let sentinel = outside.join("measure.rs");
    fs::write(&sentinel, "an operator's file\n").unwrap();
    fs::set_permissions(&sentinel, Permissions::from_mode(0o600)).unwrap();
    symlink(&outside, fixture.tree.join("src/kind")).unwrap();
    let stood = |path: &Path| {
        let mode = fs::symlink_metadata(path).unwrap().permissions().mode() & 0o7777;
        (fs::read_to_string(path).unwrap(), mode)
    };
    let refused = overlaid_in(&fixture);
    assert_eq!(
        stood(&sentinel),
        ("an operator's file\n".to_owned(), 0o600),
        "the file outside the tree keeps its bytes and its mode"
    );
    assert_eq!(
        names_in(&outside),
        ["measure.rs"],
        "and gains no file beside it"
    );
    let stands = "src/kind stands in the start tree".to_owned();
    assert_eq!(refused, Err(stands.clone()), "a link at the module's path");
    fs::remove_file(fixture.tree.join("src/kind")).unwrap();
    fs::create_dir(fixture.tree.join("src/kind")).unwrap();
    assert_eq!(
        overlaid_in(&fixture),
        Err(stands.clone()),
        "a directory there"
    );
    fs::remove_dir(fixture.tree.join("src/kind")).unwrap();
    fs::write(fixture.tree.join("src/kind"), "a file\n").unwrap();
    assert_eq!(overlaid_in(&fixture), Err(stands), "a file there");
    fs::remove_file(fixture.tree.join("src/kind")).unwrap();
    assert_eq!(overlaid_in(&fixture), Ok(()), "the path cleared");

    let fixture = with_start_tree();
    let moved = fixture.root.join("moved-src");
    fs::rename(fixture.tree.join("src"), &moved).unwrap();
    symlink(&moved, fixture.tree.join("src")).unwrap();
    let held = names_in(&moved);
    let refused = overlaid_in(&fixture);
    assert_eq!(
        names_in(&moved),
        held,
        "no module directory behind the link"
    );
    assert_eq!(fs::read_to_string(moved.join("tests.rs")).unwrap(), TESTS);
    let linked = "src is a link in the start tree".to_owned();
    assert_eq!(refused, Err(linked), "a link above the module");

    let fixture = with_start_tree();
    let target = fixture.root.join("outside-tests.rs");
    fs::write(&target, TESTS).unwrap();
    let tests = fixture.tree.join("src/tests.rs");
    fs::remove_file(&tests).unwrap();
    symlink(&target, &tests).unwrap();
    let refused = overlaid_in(&fixture);
    assert_eq!(
        fs::read_to_string(&target).unwrap(),
        TESTS,
        "the target's bytes"
    );
    assert!(
        fs::symlink_metadata(fixture.tree.join("src/kind")).is_err(),
        "no file of the module is written"
    );
    let irregular = "src/tests.rs is no regular file of the start tree".to_owned();
    assert_eq!(
        refused,
        Err(irregular),
        "a file of test modules that is a link"
    );

    let fixture = with_start_tree();
    let second = fixture.root.join("second-name.rs");
    fs::hard_link(fixture.tree.join("src/tests.rs"), &second).unwrap();
    let refused = overlaid_in(&fixture);
    assert_eq!(
        fs::read_to_string(&second).unwrap(),
        TESTS,
        "the second name's bytes"
    );
    assert!(
        fs::symlink_metadata(fixture.tree.join("src/kind")).is_err(),
        "no file of the module is written"
    );
    let named_twice = "src/tests.rs has a second name".to_owned();
    assert_eq!(
        refused,
        Err(named_twice),
        "a file of test modules with a second name outside the tree"
    );
    fs::remove_file(&second).unwrap();
    assert_eq!(overlaid_in(&fixture), Ok(()), "the second name removed");

    let fixture = with_start_tree();
    let moved = fixture.root.join("moved-tree");
    fs::rename(&fixture.tree, &moved).unwrap();
    symlink(&moved, &fixture.tree).unwrap();
    let held = names_in(&moved.join("src"));
    let refused = overlaid_in(&fixture);
    assert_eq!(
        names_in(&moved.join("src")),
        held,
        "no module directory behind a root that is a link"
    );
    assert_eq!(
        fs::read_to_string(moved.join("src/tests.rs")).unwrap(),
        TESTS,
        "and the file of test modules there keeps its bytes"
    );
    let rootless = format!("{} is no directory", fixture.tree.display());
    assert_eq!(refused, Err(rootless), "a root that is a link");

    // A directory above the module whose lookup fails otherwise than as absent: the path leads through a regular file.
    let fixture = with_start_tree();
    let through = Kind {
        module: "src/tests.rs/deep/kind",
        ..fixture.kind()
    };
    let environ = children(&fixture.caller);
    let refused = overlaid(
        &through,
        &fixture.top,
        &fixture.head,
        &fixture.tree,
        &environ,
    );
    let unread = fixture.tree.join("src/tests.rs/deep");
    assert_eq!(
        refused,
        Err(format!("{}: NotADirectory", unread.display())),
        "a directory above the module that cannot be read, by its own path"
    );
    assert_eq!(
        fs::read_to_string(fixture.tree.join("src/tests.rs")).unwrap(),
        TESTS,
        "and nothing is written"
    );
}

/// A start commit whose file of test modules holds the line to add behind twice, or not at all,
/// gives a start tree that the overlay's check of the one changed line refuses, and a module that
/// holds a link is refused by the link's path. Each refusal leaves the start tree and no copy.
#[test]
fn an_overlay_the_start_commit_or_the_module_cannot_take_is_refused_behind_the_start_tree() {
    let one_line = "the tests' file gained another change than the one line";
    for tests in [
        "mod gated;\nmod gated;\n",
        "mod first;\nmod last;\n",
        " mod gated;\n",
    ] {
        let mut fixture = Fixture::new();
        fixture.git(&["checkout", "--quiet", "--detach", &fixture.start]);
        fixture.write("src/tests.rs", tests);
        fixture.start = fixture.committed();
        fixture.git(&["checkout", "--quiet", "main"]);
        let (result, said) = fixture.run();
        assert_eq!(
            (result, said.as_str()),
            (Err(one_line.to_owned()), ""),
            "{tests:?}"
        );
        assert!(
            fixture.tree.join("src/kind/mod.rs").is_file(),
            "the start tree stays"
        );
        assert_eq!(names_in(&fixture.into), [""; 0]);
    }

    let mut fixture = Fixture::new();
    symlink("measure.rs", fixture.top.join("src/kind/linked.rs")).unwrap();
    fixture.head = fixture.committed();
    let (result, _) = fixture.run();
    let link = "src/kind/linked.rs is no regular file of head's module".to_owned();
    assert_eq!(result, Err(link));
    assert_eq!(names_in(&fixture.into), [""; 0]);

    let mut fixture = Fixture::new();
    fixture.start = "0".repeat(40);
    let (result, said) = fixture.run();
    let refusal = result.expect_err("a start commit the checkout does not hold");
    assert!(refusal.contains("worktree add --detach"), "{refusal}");
    assert_eq!(said, "");
    assert!(
        fs::symlink_metadata(&fixture.tree).is_err(),
        "no start tree"
    );
}

/// The start tree is made with no hook. A `post-checkout` hook of the checkout runs where a worktree
/// is added by hand in a caller's environment, and it could write a file into the new tree that
/// Cargo reads and an exclude rule hides; at the tool's making of the start tree it does not run.
#[test]
fn the_start_tree_is_made_with_no_hook_of_the_checkout_run() {
    let fixture = Fixture::new();
    let hooks = fixture.top.join(".git/hooks");
    fs::create_dir_all(&hooks).unwrap();
    let ran = fixture.root.join("hook-ran");
    let hook = format!("#!/bin/sh\necho ran > '{}'\n", ran.display());
    installed(&hooks.join("post-checkout"), &hook);
    let by_hand = fixture.root.join("by-hand");
    let by_hand = by_hand.to_str().expect("the path is UTF-8");
    converting(
        &fixture,
        &["worktree", "add", "--detach", by_hand, &fixture.start],
    );
    assert!(
        ran.is_file(),
        "the premise: Git runs the hook at a worktree's checkout"
    );
    fs::remove_file(&ran).unwrap();

    let (result, _) = fixture.run();
    assert!(result.is_ok(), "{result:?}");
    assert!(
        fs::symlink_metadata(&ran).is_err(),
        "no hook ran at the start tree's making"
    );
}

/// `stale` gives the file at `path` a modification time a minute back and leaves its bytes as
/// they stand, so the index entry of a tracked file no longer matches the file's status while its
/// content does. The next Git that refreshes that index reads the file again and has an entry to
/// write, whatever the times of the checkout that made it.
fn stale(path: &Path) {
    let earlier = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
    let file = fs::File::options().write(true).open(path).unwrap();
    file.set_modified(earlier).unwrap();
}

/// No hook of the checkout's hooks' directory runs at a read of the tool that finds an index entry
/// to refresh. Git runs a `post-index-change` hook wherever it writes an index, and a `status` or
/// a `diff` that refreshed a stale entry writes the index behind the entries it has collected: the
/// premise shows it by a status read in a caller's environment, over a worktree added by hand
/// whose one tracked file went stale. The tool's clean check of a checkout that holds such an
/// entry, its making of the start tree and its four checks over a start tree that holds one then
/// run no hook: a file that such a hook wrote into the start tree would stand behind every check
/// and ahead of the build. The clean check also leaves the checkout's index byte for byte as it
/// stood: each child starts with no optional lock, so its status read writes no index.
#[test]
fn no_hook_of_the_checkout_runs_at_a_read_of_the_tool_that_finds_a_stale_index_entry() {
    let fixture = Fixture::new();
    let by_hand = fixture.root.join("by-hand");
    let added = by_hand.to_str().expect("the path is UTF-8");
    fixture.git(&["worktree", "add", "--detach", added, &fixture.start]);
    let hooks = fixture.top.join(".git/hooks");
    fs::create_dir_all(&hooks).unwrap();
    let ran = fixture.root.join("hook-ran");
    let hook = format!("#!/bin/sh\necho ran > '{}'\n", ran.display());
    installed(&hooks.join("post-index-change"), &hook);
    stale(&by_hand.join("src/cell.rs"));
    converting(&fixture, &["-C", added, "status", "--porcelain"]);
    assert!(
        ran.is_file(),
        "the premise: a status read that refreshes a stale entry writes the index and runs the hook"
    );
    fs::remove_file(&ran).unwrap();

    stale(&fixture.top.join("src/cell.rs"));
    let index = fixture.top.join(".git/index");
    let before = fs::read(&index).expect("the checkout holds an index");
    let (result, _) = fixture.run();
    assert!(result.is_ok(), "{result:?}");
    assert!(
        fs::symlink_metadata(&ran).is_err(),
        "no hook ran at the clean check of a checkout with a stale entry, nor at the start tree's making"
    );
    assert!(
        fs::read(&index).unwrap() == before,
        "the clean check wrote no index of the checkout"
    );

    fs::remove_dir_all(fixture.tree.join("target")).unwrap();
    stale(&fixture.tree.join("src/cell.rs"));
    let environ = children(&fixture.caller);
    let kind = fixture.kind();
    assert_eq!(
        checked(&kind, &fixture.top, &fixture.head, &fixture.tree, &environ),
        Ok(()),
        "a stale entry changes no check"
    );
    assert!(
        fs::symlink_metadata(&ran).is_err(),
        "no hook ran at the four checks of a start tree with a stale entry"
    );
}

/// `converting` runs Git in the fixture's checkout as a caller's shell would: with the caller's
/// `PATH` and `HOME`, and with none of the variables that keep the tool's Git apart from the files
/// under that home. It reads no configuration and no attributes file of the host's system, so what
/// it converts, which hook it runs and which file it ignores rest on the fixture's own files
/// alone. It returns what that Git printed.
fn converting(fixture: &Fixture, args: &[&str]) -> String {
    let kept =
        |name: &str| crate::environ::get(&fixture.caller, name).expect("the caller holds it");
    let ran = Command::new(host_git())
        .arg("-C")
        .arg(&fixture.top)
        .args(args)
        .env_clear()
        .env("PATH", kept("PATH"))
        .env("HOME", kept("HOME"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_ATTR_NOSYSTEM", "1")
        .output()
        .expect("git starts");
    let said = String::from_utf8_lossy(&ran.stderr);
    assert!(ran.status.success(), "git {args:?}: {said}");
    String::from_utf8(ran.stdout).expect("git prints text")
}

/// `unconverted` plants `text` at `at` under the caller's home of a fixture and holds two things. A
/// worktree added by hand under that home checks `src/cell.rs` out with other line endings, so a
/// Git that reads the planted file converts a tracked file of the start commit. The tool's start
/// tree then holds that file and the file of test modules as the start commit and the overlay give
/// them.
#[track_caller]
fn unconverted(at: &str, text: &str) {
    let fixture = Fixture::new();
    let planted = fixture.root.join("home").join(at);
    fs::create_dir_all(planted.parent().expect("a file has a directory")).unwrap();
    fs::write(&planted, text).unwrap();
    let by_hand = fixture.root.join("by-hand");
    let added = by_hand.to_str().expect("the path is UTF-8");
    converting(
        &fixture,
        &["worktree", "add", "--detach", added, &fixture.start],
    );
    assert_eq!(
        fs::read_to_string(by_hand.join("src/cell.rs")).unwrap(),
        "the start commit's cell\r\n",
        "{at}: the premise: a Git that reads the file converts at checkout"
    );

    let (result, _) = fixture.run();
    assert!(result.is_ok(), "{at}: {result:?}");
    let tree = |path: &str| fs::read_to_string(fixture.tree.join(path)).unwrap();
    assert_eq!(tree("src/cell.rs"), "the start commit's cell\n", "{at}");
    let declared = TESTS.replace("mod gated;\n", "mod gated;\nmod kind;\n");
    assert_eq!(tree("src/tests.rs"), declared, "{at}");
}

/// A Git child of the tool reads no attributes file under the caller's home. Git reads the file
/// at `.config/git/attributes` there by default, with no configuration that names it, and the one
/// planted here gives one tracked file of the start commit other line endings at its checkout. The
/// four checks would pass such a tree, since they read it through the same conversion. The tool's
/// start tree holds the file as the start commit does.
#[test]
fn an_attributes_file_under_the_caller_s_home_converts_no_tracked_file_of_the_start_tree() {
    unconverted(".config/git/attributes", "src/cell.rs text eol=crlf\n");
}

/// A Git child of the tool reads no configuration under the caller's home, at either of its two
/// places: one that converts the line endings of every text file at a checkout leaves the tool's
/// start tree as the start commit holds it.
#[test]
fn a_configuration_under_the_caller_s_home_converts_no_tracked_file_of_the_start_tree() {
    for at in [".gitconfig", ".config/git/config"] {
        unconverted(at, "[core]\n\tautocrlf = true\n");
    }
}

/// A Git child of the tool reads no excludes file under the caller's home. Git reads the file at
/// `.config/git/ignore` there by default, with no configuration that names it, and the one planted
/// here covers one file of the overlay. A status read in a caller's environment, over a worktree
/// added by hand that holds the file, lists the file as ignored: a Git that reads the planted file
/// would give the overlay's status check an ignored entry where the check holds an untracked one,
/// and the check would refuse the tree the tool laid. A Git in the environment of the tool's
/// children lists the same file as untracked, and the tool's run passes.
#[test]
fn an_excludes_file_under_the_caller_s_home_hides_no_file_of_the_overlay_from_the_status_check() {
    let fixture = Fixture::new();
    let planted = fixture.root.join("home/.config/git/ignore");
    fs::create_dir_all(planted.parent().expect("a file has a directory")).unwrap();
    fs::write(&planted, "measure.rs\n").unwrap();
    let by_hand = fixture.root.join("by-hand");
    let added = by_hand.to_str().expect("the path is UTF-8");
    converting(
        &fixture,
        &["worktree", "add", "--detach", added, &fixture.start],
    );
    fs::create_dir_all(by_hand.join("src/kind")).unwrap();
    fs::write(by_hand.join("src/kind/measure.rs"), "the measure case\n").unwrap();
    let read = [
        "-C",
        added,
        "status",
        "--porcelain",
        "--untracked-files=all",
        "--ignored",
    ];
    assert_eq!(
        converting(&fixture, &read),
        "!! src/kind/measure.rs\n",
        "the premise: a Git that reads the file lists the overlay's file as ignored"
    );
    assert_eq!(
        fixture.git(&read),
        "?? src/kind/measure.rs\n",
        "a Git of the tool's children lists it as untracked"
    );
    let (result, _) = fixture.run();
    assert!(result.is_ok(), "{result:?}");
}

/// The clean check reads the checkout's status by the checkout's own exclude rules alone. An
/// untracked file that only the excludes file under the caller's home covers is in no line of a
/// status read in a caller's environment, and the tool refuses the checkout as not clean, ahead
/// of any write. The same pattern in the checkout's `.git/info/exclude` is a rule of the checkout,
/// which the tool's Git reads: the run then passes.
#[test]
fn an_untracked_file_that_only_the_caller_s_home_excludes_refuses_the_checkout_as_not_clean() {
    let fixture = Fixture::new();
    let planted = fixture.root.join("home/.config/git/ignore");
    fs::create_dir_all(planted.parent().expect("a file has a directory")).unwrap();
    fs::write(&planted, "*.orig\n").unwrap();
    fixture.write(
        "src/left.orig",
        "a file the caller's status does not list\n",
    );
    let read = ["status", "--porcelain", "--untracked-files=all"];
    assert_eq!(
        converting(&fixture, &read),
        "",
        "the premise: a status read in a caller's environment does not list the file"
    );
    fixture.unwritten(&format!("the checkout of {} is not clean", fixture.head));

    let info = fixture.top.join(".git/info");
    fs::create_dir_all(&info).unwrap();
    fs::write(info.join("exclude"), "*.orig\n").unwrap();
    let (result, _) = fixture.run();
    assert!(result.is_ok(), "a rule of the checkout: {result:?}");
}

/// The compiler line of the library's test target in the forms the reader meets: `settings` stands
/// behind the line's ` --test`.
fn compiled_with(settings: &str) -> String {
    format!(
        "     Running `/opt/rustc --crate-name pkg --edition=2024 src/lib.rs --test{settings} -C opt-level=3`"
    )
}

fn refused_units(lines: usize, settings: &str) -> Result<(), String> {
    Err(format!(
        "the library's test target was not compiled once at one codegen unit: {lines} line(s),{settings}"
    ))
}

#[test]
fn one_compiler_line_of_the_test_target_at_one_codegen_unit_passes_the_reader() {
    let one = compiled_with(" -C codegen-units=1");
    assert_eq!(one, COMPILED, "premise: the line of the passing build");
    let log = format!(
        "   Compiling pkg v0.1.0 (/tree)\n{one}\n    Finished `release` profile [optimized] target(s)\n"
    );
    assert_eq!(one_unit("pkg", &log), Ok(()));

    let other = one.replace("--crate-name pkg ", "--crate-name other ");
    let library = one.replace(" --test", " --crate-type lib");
    let units = " -C codegen-units=16";
    for beside in [
        other.replace("-units=1", "-units=16"),
        library.replace("-units=1", "-units=16"),
    ] {
        let log = format!("{beside}\n{one}\n{beside}\n");
        assert_eq!(
            one_unit("pkg", &log),
            Ok(()),
            "{beside}: a line of another target"
        );
        assert_eq!(
            one_unit("pkg", &beside),
            refused_units(0, ""),
            "{beside}{units}"
        );
    }

    let ahead = one.replace("`/opt/rustc", "`/opt/has -C codegen-units=9/rustc");
    assert_eq!(
        one_unit("pkg", &ahead),
        Ok(()),
        "the program's path is not read"
    );
    for inside in [
        " --out-dir /tree/a-Ccodegen-units=3/deps",
        " -L dependency=/tree/x--codegen=codegen-units=3",
        " --cfg feature=\"-C_codegen-units=3\"",
        " --remap-path-prefix=-Ccodegen-units=3",
    ] {
        let line = compiled_with(&format!(" -C codegen-units=1{inside}"));
        assert_eq!(
            one_unit("pkg", &line),
            Ok(()),
            "{inside}: behind another character"
        );
    }
}

#[test]
fn no_line_two_lines_another_unit_count_and_a_count_stated_twice_are_refused_by_the_reader() {
    assert_eq!(one_unit("pkg", ""), refused_units(0, ""));
    let finished = "    Finished `release` profile [optimized] target(s) in 0.01s\n";
    assert_eq!(one_unit("pkg", finished), refused_units(0, ""));
    assert_eq!(
        one_unit("pkg", &compiled_with("")),
        refused_units(1, ""),
        "no setting"
    );

    let one = " -C codegen-units=1";
    let twice = format!("{COMPILED}\n{COMPILED}\n");
    assert_eq!(
        one_unit("pkg", &twice),
        refused_units(2, &format!("{one},{one}"))
    );
    let unset = compiled_with("");
    for two in [
        format!("{COMPILED}\n{unset}\n"),
        format!("{unset}\n{COMPILED}\n"),
    ] {
        let refused = refused_units(2, one);
        assert_eq!(one_unit("pkg", &two), refused, "two lines with one setting");
    }

    let spellings = [
        " -C codegen-units=",
        " -Ccodegen-units=",
        " --C codegen-units=",
        " --C=codegen-units=",
        " -C=codegen-units=",
        " --codegen codegen-units=",
        " --codegen=codegen-units=",
        " -vC codegen-units=",
        " -vCcodegen-units=",
        " -C codegen_units=",
        " -Ccodegen_units=",
        " --C=codegen_units=",
        " --codegen codegen_units=",
        " --codegen=codegen_units=",
    ];
    for spelling in spellings {
        for count in ["16", "0", "01", "1x", ""] {
            let setting = format!("{spelling}{count}");
            if setting == one {
                continue;
            }
            let other = one_unit("pkg", &compiled_with(&setting));
            assert_eq!(
                other,
                refused_units(1, &setting),
                "{setting}: another count or spelling"
            );
        }
        let again = format!("{spelling}1");
        let stated_twice = one_unit("pkg", &compiled_with(&format!("{one}{again}")));
        assert_eq!(
            stated_twice,
            refused_units(1, &format!("{one},{again}")),
            "{again}"
        );
    }
    let other_spelling = one_unit("pkg", &compiled_with(" -Ccodegen-units=1"));
    assert_eq!(other_spelling, refused_units(1, " -Ccodegen-units=1"));

    let in_a_path = compiled_with(&format!(
        "{one} --out-dir /tree/has -C codegen-units=1/deps"
    ));
    let counted = format!("{one}, -C codegen-units=1/deps");
    assert_eq!(
        one_unit("pkg", &in_a_path),
        refused_units(1, &counted),
        "behind a space"
    );
}

#[test]
fn the_build_s_one_executable_line_names_a_regular_file_with_an_execute_bit() {
    let scratch = Scratch::new("baseline-executor-named");
    let tree = fs::canonicalize(&scratch.0).unwrap();
    let runs = tree.join("runs");
    installed(&runs, "#!/bin/sh\n");
    fs::write(tree.join("plain"), "a file with no execute bit\n").unwrap();
    let finished = "    Finished `release` profile [optimized] target(s) in 0.01s";
    let named = |paths: &[&str]| {
        let lines: Vec<String> = paths
            .iter()
            .map(|path| format!("  Executable `{path}`"))
            .collect();
        format!("{COMPILED}\n{finished}\n{}\n", lines.join("\n"))
    };
    let whole = runs.to_str().unwrap();
    assert_eq!(executable(&named(&[whole]), &tree), Ok(runs.clone()));
    assert_eq!(
        executable(&named(&["runs"]), &tree),
        Ok(runs.clone()),
        "read against the tree"
    );
    let unpadded = format!("Executable `{whole}`");
    assert_eq!(
        executable(&unpadded, &tree),
        Ok(runs.clone()),
        "no space ahead"
    );

    let refused = Err("the build named no one executable".to_owned());
    let plain = tree.join("plain");
    let absent = tree.join("absent");
    for log in [
        String::new(),
        format!("{COMPILED}\n{finished}\n"),
        named(&[whole, whole]),
        named(&[whole, "plain"]),
        named(&[plain.to_str().unwrap()]),
        named(&[absent.to_str().unwrap()]),
        named(&[tree.to_str().unwrap()]),
        named(&[""]),
        format!("  Executable `{whole}` (bin)\n"),
        format!("  Executable unittests src/lib.rs ({whole})\n"),
        format!("  executable `{whole}`\n"),
        format!("  Fresh Executable `{whole}`\n"),
    ] {
        assert_eq!(executable(&log, &tree), refused, "{log:?}");
    }
}

/// Each refusal of the build and of the staged file's reads, through a stand-in for Cargo that
/// leaves another build or another executable. Each leaves the start tree where it stands and no
/// entry in the receiving directory, so no staged file and no copy.
#[test]
fn a_build_or_a_staged_file_that_fails_a_read_is_refused_and_leaves_no_staged_file() {
    let numbered: Vec<String> = (1..=50).map(|line| format!("error: line {line}")).collect();
    let failed_lines = numbered[11..].join("\n") + "\n  Executable `";
    let probe_failed = format!("printf '%s\\n' 'test {PROBE} ... FAILED'; exit 101");
    let no_case = "printf '%s\\n' 'test result: ok. 0 passed; 0 failed; 0 ignored'";
    let other_measure = format!("printf '%s\\n' '{PROBE}: test' '{MEASURE}_more: test'");
    let a_benchmark = format!("printf '%s\\n' '{PROBE}: test' '{MEASURE}: benchmark'");
    let units = " -C codegen-units=16";
    let unit_count = refused_units(1, units).unwrap_err();
    let rows = [
        (
            Stand {
                compiled: numbered.clone(),
                exit: 101,
                ..Stand::default()
            },
            "the measure build failed",
            failed_lines.as_str(),
        ),
        (
            Stand {
                compiled: vec![compiled_with(units)],
                ..Stand::default()
            },
            unit_count.as_str(),
            "",
        ),
        (
            Stand {
                named: 0,
                ..Stand::default()
            },
            "the build named no one executable",
            "",
        ),
        (
            Stand {
                named: 2,
                ..Stand::default()
            },
            "the build named no one executable",
            "",
        ),
        (
            Stand {
                listing: "exit 1".to_owned(),
                ..Stand::default()
            },
            "the executable lists no cases",
            "",
        ),
        (
            Stand {
                listing: format!("printf '%s\\n' '{PROBE}: test'"),
                ..Stand::default()
            },
            "the executable holds no measure case of the kind",
            "",
        ),
        (
            Stand {
                listing: other_measure,
                ..Stand::default()
            },
            "the executable holds no measure case of the kind",
            "",
        ),
        (
            Stand {
                listing: a_benchmark,
                ..Stand::default()
            },
            "the executable holds no measure case of the kind",
            "",
        ),
        (
            Stand {
                probe: probe_failed,
                ..Stand::default()
            },
            "the probe failed",
            "test cell::measure::built_at_the_shipped_tick ... FAILED\n",
        ),
        (
            Stand {
                probe: no_case.to_owned(),
                ..Stand::default()
            },
            "the probe ran no one case",
            "",
        ),
    ];
    for (stand, refusal, shown) in rows {
        let fixture = Fixture::new();
        fixture.stand(&stand);
        let (result, said) = fixture.run();
        assert_eq!(result, Err(refusal.to_owned()));
        assert!(
            said.starts_with(shown) && (said.is_empty() == shown.is_empty()),
            "{refusal}: {said}"
        );
        assert!(
            fixture.tree.join("src/kind/mod.rs").is_file(),
            "{refusal}: the start tree stays"
        );
        assert_eq!(names_in(&fixture.into), [""; 0], "{refusal}");
    }

    let fixture = Fixture::new();
    let changed = format!("echo changed >> '{}'; ", fixture.built().display());
    fixture.stand(&Stand {
        probe: changed + &Stand::default().probe,
        ..Stand::default()
    });
    let (result, said) = fixture.run();
    let other_bytes = "the copy holds other bytes than the executable".to_owned();
    assert_eq!((result, said.as_str()), (Err(other_bytes), ""));
    assert_eq!(names_in(&fixture.into), [""; 0]);

    for version in ["exit 1", "true", "echo one; echo two"] {
        let fixture = Fixture::new();
        installed(
            &fixture.root.join("bin/rustc"),
            &format!("#!/bin/sh\n{version}\n"),
        );
        let (result, _) = fixture.run();
        let unstated = "the compiler states no version".to_owned();
        assert_eq!(result, Err(unstated), "{version}");
        assert_eq!(names_in(&fixture.into), [""; 0], "{version}");
    }
}

/// The publication is a hard link that replaces nothing: an entry that stands at the copy's name
/// when the tool publishes, a link included, keeps its bytes and its mode, and no staged file stays.
#[test]
fn a_name_or_a_link_that_stands_at_the_publication_is_refused_with_nothing_written() {
    let fixture = Fixture::new();
    let (result, _) = fixture.run();
    assert!(result.is_ok(), "{result:?}");
    let (kind, environ) = (fixture.kind(), children(&fixture.caller));
    let into = fixture.into.to_str().unwrap();
    let publish = |copy: &Path| {
        let mut said = Vec::new();
        let names = [into, copy.to_str().unwrap()];
        let sum = published(
            &kind,
            &fixture.built(),
            names,
            &fixture.tree,
            &environ,
            &mut said,
        );
        assert_eq!(said, b"");
        sum
    };
    let mut entries = names_in(&fixture.into);
    let refused = |copy: &Path| {
        Err(format!(
            "{} cannot be published: the name stands, or {into} takes no hard link",
            copy.display()
        ))
    };
    let listed = |entries: &[String]| {
        let mut found = names_in(&fixture.into);
        found.sort_unstable();
        let mut expected = entries.to_vec();
        expected.sort_unstable();
        assert_eq!(found, expected, "no staged file stays");
    };

    let standing = fixture.into.join("standing");
    fs::write(&standing, "an entry at the copy's name\n").unwrap();
    fs::set_permissions(&standing, Permissions::from_mode(0o600)).unwrap();
    entries.push("standing".to_owned());
    assert_eq!(publish(&standing), refused(&standing));
    assert_eq!(
        fs::read_to_string(&standing).unwrap(),
        "an entry at the copy's name\n"
    );
    let mode = fs::metadata(&standing).unwrap().permissions().mode() & 0o7777;
    assert_eq!(mode, 0o600, "the entry's mode");
    listed(&entries);

    let nowhere = fixture.into.join("nowhere");
    symlink("absent", &nowhere).unwrap();
    entries.push("nowhere".to_owned());
    assert_eq!(
        publish(&nowhere),
        refused(&nowhere),
        "a link that leads nowhere"
    );
    assert_eq!(fs::read_link(&nowhere).unwrap(), Path::new("absent"));
    assert!(
        fs::symlink_metadata(fixture.into.join("absent")).is_err(),
        "nothing at the target"
    );
    listed(&entries);

    let linked = fixture.into.join("linked");
    symlink("standing", &linked).unwrap();
    entries.push("linked".to_owned());
    assert_eq!(publish(&linked), refused(&linked), "a link to a file");
    assert_eq!(
        fs::read_to_string(&standing).unwrap(),
        "an entry at the copy's name\n"
    );
    listed(&entries);

    let directory = fixture.into.join("directory");
    fs::create_dir(&directory).unwrap();
    entries.push("directory".to_owned());
    assert_eq!(publish(&directory), refused(&directory), "a directory");
    assert_eq!(names_in(&directory), [""; 0]);
    listed(&entries);

    let fresh = fixture.into.join("fresh");
    let bytes = fs::read(fixture.built()).unwrap();
    assert_eq!(publish(&fresh), Ok(hexdigest(&bytes)));
    assert_eq!(fs::read(&fresh).unwrap(), bytes);
    entries.push("fresh".to_owned());
    listed(&entries);
}

/// The kind's constants stand once, in the tool. This case holds them to the files that state the
/// same names: the file of test modules, the module's two forms, the two cases' ids as their files
/// declare them, and the recipe and the rule file of the kind, which name each constant in prose.
#[test]
fn the_constants_of_io2_are_the_names_the_checkout_and_the_kind_s_recipe_state() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let read = |path: &str| {
        fs::read_to_string(top.join(path)).unwrap_or_else(|error| panic!("{path}: {error}"))
    };
    let io2 = named("io2".as_ref()).expect("the kind the tool holds");
    assert_eq!(
        (io2.start, io2.module, io2.measure),
        (IO2.start, IO2.module, IO2.measure)
    );
    for other in ["", "ebs", "hdd", "IO2", "io2 ", "io"] {
        assert!(named(other.as_ref()).is_none(), "{other:?} names no kind");
    }
    assert!(
        IO2.start.len() == 40 && crate::git::is_object_id(IO2.start),
        "a full commit id"
    );

    let tests = read(IO2.tests);
    let lines: Vec<&str> = tests.lines().collect();
    let behind: Vec<usize> = (0..lines.len())
        .filter(|at| lines[*at] == IO2.behind)
        .collect();
    let [behind] = behind[..] else {
        panic!(
            "{} holds the line {:?} {} times",
            IO2.tests,
            IO2.behind,
            behind.len()
        );
    };
    // The checkout's file may gate the module by an attribute line of its own: the lines between the two, if any, are one `#[cfg(test)]` and nothing else.
    let between: Vec<&str> = (lines[behind + 1..].iter().copied())
        .take_while(|line| line.trim_start().starts_with("#["))
        .collect();
    assert!(
        matches!(between[..], [] | ["#[cfg(test)]"]),
        "the lines between the two are one `#[cfg(test)]` at most: {between:?}"
    );
    assert_eq!(
        lines.get(behind + 1 + between.len()),
        Some(&IO2.added),
        "the module's line is the first line behind it that is no attribute line"
    );
    assert_eq!(lines.iter().filter(|line| **line == IO2.added).count(), 1);
    let below = IO2.tests.strip_suffix(".rs").expect("a Rust file");
    let module = IO2
        .added
        .strip_prefix("mod ")
        .and_then(|name| name.strip_suffix(';'));
    assert_eq!(
        Some(IO2.module),
        module.map(|name| format!("{below}/{name}")).as_deref()
    );
    for form in IO2.form {
        assert!(top.join(IO2.module).join(form).is_file(), "{form}");
    }

    let id = |file: &str, case: &str| {
        let path = file
            .strip_prefix("crates/kestrike/src/")
            .expect("a file of the package");
        let path = path.strip_suffix(".rs").expect("a Rust file");
        format!("{}::{case}", path.replace('/', "::"))
    };
    let declared_once = |file: &str, line: &str| {
        let text = read(file);
        let found = text.lines().filter(|found| *found == line).count();
        assert_eq!(found, 1, "{file} holds the line {line:?} once");
    };
    let measure = format!("{}/measure.rs", IO2.module);
    assert_eq!(IO2.measure, id(&measure, "measure"));
    declared_once(&measure, "fn measure() {");
    let cell = format!("{below}/cell/measure.rs");
    assert_eq!(IO2.probe, id(&cell, "built_at_the_shipped_tick"));
    declared_once(&cell, "pub(crate) fn built_at_the_shipped_tick() {");
    let manifest = read("crates/kestrike/Cargo.toml");
    let package = format!("name = \"{}\"", IO2.package);
    assert_eq!(
        manifest.lines().nth(1),
        Some(package.as_str()),
        "the package's name"
    );

    let recipe = read(&format!("{below}/cell/start-commit-recipe-io2.md"));
    let stated = [
        IO2.start,
        IO2.module,
        IO2.form[0],
        IO2.form[1],
        IO2.tests,
        IO2.behind,
        IO2.added,
        IO2.probe,
        IO2.measure,
        IO2.copy,
        IO2.staged,
    ];
    for constant in stated {
        assert!(recipe.contains(constant), "the recipe names {constant}");
    }
    let command = format!("bash scripts/tool.sh {} io2 ", super::NAME);
    assert_eq!(
        recipe.matches(&command).count(),
        1,
        "the recipe's one command line"
    );
    let rules = read("verification/measurement/targets/value-rules-io2.md");
    assert!(
        rules.contains(IO2.start),
        "the rule file names the start commit"
    );
}

#[test]
fn a_cargo_configuration_file_outside_the_start_tree_is_refused_ahead_of_any_write() {
    let mut fixture = Fixture::new();
    let refusal = |file: &Path| {
        format!(
            "{} is a Cargo configuration file outside the start tree",
            file.display()
        )
    };
    let (above, home) = (
        fixture.root.join(".cargo"),
        fixture.root.join("home/.cargo"),
    );
    for directory in [&above, &home] {
        fs::create_dir(directory).unwrap();
        for name in ["config.toml", "config"] {
            let file = directory.join(name);
            fs::write(&file, "[profile.release]\nopt-level = 1\n").unwrap();
            fixture.unwritten(&refusal(&file));
            fs::remove_file(&file).unwrap();
            symlink("nowhere", &file).unwrap();
            fixture.unwritten(&refusal(&file));
            fs::remove_file(&file).unwrap();
        }
        fs::remove_dir(directory).unwrap();
    }

    let tree = fixture.tree.clone();
    fixture.tree = fixture.root.join("absent/deeper/tree");
    fs::create_dir(&above).unwrap();
    let file = above.join("config.toml");
    fs::write(&file, "").unwrap();
    fixture.unwritten(&refusal(&file));
    fs::remove_dir_all(&above).unwrap();

    let led = fixture.root.join("led/to");
    fs::create_dir_all(&led).unwrap();
    symlink(&led, fixture.root.join("link")).unwrap();
    fixture.tree = fixture.root.join("link/tree");
    let file = fixture.root.join("led/.cargo/config.toml");
    fs::create_dir(file.parent().unwrap()).unwrap();
    fs::write(&file, "").unwrap();
    fixture.unwritten(&refusal(&file));
    fs::remove_dir_all(fixture.root.join("led/.cargo")).unwrap();
    fixture.tree = tree;

    let named = fixture.root.join("named-home");
    fs::create_dir(&named).unwrap();
    let file = named.join("config.toml");
    fs::write(&file, "").unwrap();
    let mut caller = fixture.caller.clone();
    set(&mut caller, "CARGO_HOME", named.clone().into());
    let (result, said) = fixture.run_in(&caller);
    assert_eq!((result, said.as_str()), (Err(refusal(&file)), ""));
    assert!(
        fs::symlink_metadata(&fixture.tree).is_err(),
        "no start tree"
    );
    fs::remove_file(&file).unwrap();

    let homeless: Environ = (fixture.caller.iter())
        .filter(|(name, _)| name != "HOME")
        .cloned()
        .collect();
    let unknown = "the environment holds neither CARGO_HOME nor HOME, so Cargo's home is unknown";
    let (result, said) = fixture.run_in(&homeless);
    assert_eq!((result, said.as_str()), (Err(unknown.to_owned()), ""));
    assert!(
        fs::symlink_metadata(&fixture.tree).is_err(),
        "no start tree"
    );

    let own = fixture.root.join("own-tree");
    fs::create_dir_all(own.join(".cargo")).unwrap();
    fs::write(own.join(".cargo/config.toml"), "").unwrap();
    assert_eq!(configured(&own, &children(&fixture.caller)), Ok(None));
    fs::remove_dir_all(&own).unwrap();

    fs::write(&above, "a file under the directory's name\n").unwrap();
    let beside = fixture.root.join("beside/.cargo");
    fs::create_dir_all(&beside).unwrap();
    fs::write(
        beside.join("config.toml"),
        "[profile.release]\nopt-level = 1\n",
    )
    .unwrap();
    let (result, _) = fixture.run();
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn a_start_tree_below_a_checkout_that_holds_a_cargo_configuration_is_refused() {
    let mut fixture = Fixture::new();
    fixture.write(".cargo/config.toml", "[build]\njobs = 1\n");
    fixture.head = fixture.committed();
    fixture.tree = fixture.top.join("target/tree");
    let file = fixture.top.join(".cargo/config.toml");
    fixture.unwritten(&format!(
        "{} is a Cargo configuration file outside the start tree",
        file.display()
    ));
}

#[test]
fn a_cargo_configuration_above_the_clone_is_refused_by_name_and_a_tree_elsewhere_builds() {
    let mut fixture = Fixture::new();
    let file = fixture.root.join(".cargo/config.toml");
    let settings = "[profile.release]\nopt-level = 1\n";
    fs::create_dir(fixture.root.join(".cargo")).unwrap();
    fs::write(&file, settings).unwrap();
    assert!(
        fixture.top.starts_with(&fixture.root) && fixture.tree.starts_with(&fixture.root),
        "premise: the file stands above the clone and above the first tree"
    );
    fixture.unwritten(&format!(
        "{} is a Cargo configuration file outside the start tree",
        file.display()
    ));

    let other = Scratch::new("baseline-executor-elsewhere");
    let elsewhere = fs::canonicalize(&other.0).expect("the second scratch directory resolves");
    assert!(
        !elsewhere.starts_with(&fixture.root),
        "premise: the second tree stands below another directory"
    );
    fixture.tree = elsewhere.join("tree");
    fixture.stand(&Stand::default());
    let (result, said) = fixture.run();
    let published = format!("{} sha256 ", fixture.copy().display());
    assert!(
        matches!(&result, Ok(line) if line.starts_with(&published)),
        "{result:?}"
    );
    assert_eq!(said, "");
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        settings,
        "the file above the clone stays as the operator wrote it"
    );
}

#[test]
fn a_run_names_the_build_s_log_on_its_caller_s_standard_error_once_it_starts_the_build() {
    let fixture = Fixture::new();
    let kind = fixture.kind();
    let image = fixture.root.join("bin/tools");
    let mut run = Run {
        kind: &kind,
        top: &fixture.top,
        tree: fixture.tree.as_os_str(),
        into: fixture.into.as_os_str(),
        caller: &fixture.caller,
        image: image.as_os_str(),
    };
    let mut said = Vec::new();
    assert!(built(&run, &mut said).is_ok());
    let log = fixture.tree.join("target/measure-build.log");
    let line = format!(
        "baseline-executor: the build's lines go to {}; it writes nothing here for tens of minutes\n",
        log.display()
    );
    assert_eq!(String::from_utf8(said).unwrap(), line);
    assert!(log.is_file(), "the line names the build's log");
    let absent = fixture.root.join("absent");
    run.into = absent.as_os_str();
    let mut said = Vec::new();
    assert!(built(&run, &mut said).is_err());
    assert_eq!(said, b"");
}

const BUILD_START: &str = "KESTRIKE_BASELINE_BUILD_START";
const BUILD_ROOT: &str = "KESTRIKE_BASELINE_BUILD_ROOT";
const SIGNALLED: &str = "#!/bin/sh\n\
    trap 'echo TERM > \"$0.signal\"; exit 0' TERM\n\
    echo $$ > \"$0.pid\"\n\
    while :; do sleep 0.05; done\n";

fn build_role() {
    let root = PathBuf::from(std::env::var_os(BUILD_ROOT).expect("the role is given its root"));
    let caller: Environ = vec![
        ("PATH".into(), "/usr/bin:/bin".into()),
        ("HOME".into(), root.clone().into()),
    ];
    let kind = Kind {
        package: "pkg",
        ..IO2
    };
    let image = root.join("bin/tools");
    let places = [root.as_path(), &root.join("tree")];
    let ended = exempt(|| {
        compiled(
            &kind,
            places,
            &children(&caller),
            image.as_os_str(),
            &mut Vec::new(),
        )
    });
    panic!("the build's supervisor ended: {:?}", ended.err());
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

#[test]
fn the_build_s_supervisor_takes_sigterm_when_a_signal_ends_the_process_that_started_it() {
    const NAME: &str =
        "the_build_s_supervisor_takes_sigterm_when_a_signal_ends_the_process_that_started_it";
    if started_again(BUILD_START).is_some() {
        return build_role();
    }
    let limit = std::time::Duration::from_secs(60);
    let mut unheard = Vec::new();
    for signal in ["INT", "HUP", "TERM", "KILL"] {
        let scratch = Scratch::new("baseline-parent");
        let root = fs::canonicalize(&scratch.0).expect("the scratch directory resolves");
        for name in ["bin", "tree"] {
            fs::create_dir(root.join(name)).expect("a directory of the case is made");
        }
        installed(&root.join("bin/tools"), SIGNALLED);
        let mut role = Command::new("env");
        role.arg("--default-signal=INT,HUP,TERM")
            .arg(std::env::current_exe().expect("the test executable is named"))
            .args([
                "--exact",
                &case_id(module_path!(), NAME),
                "--test-threads=1",
            ])
            .env(BUILD_ROOT, &root)
            .env("LLVM_PROFILE_FILE", "/dev/null")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        let start = Start::of(&mut role, BUILD_START);
        let mut role = role.spawn().expect("the role starts");
        let started = stands_within(&root.join("bin/tools.pid"), limit);
        let sent = Command::new("kill")
            .args(["-s", signal, &role.id().to_string()])
            .status();
        let ended = role.wait().expect("the role is reaped");
        assert!(started, "{signal}: the role started the supervisor");
        assert!(sent.is_ok_and(|sent| sent.success()), "{signal} is sent");
        assert_eq!(ended.code(), None, "{signal} ended the role");
        start.expect_taken();
        if !stands_within(&root.join("bin/tools.signal"), limit / 3) {
            let pid = fs::read_to_string(root.join("bin/tools.pid"));
            let pid = pid.expect("the supervisor's id reads");
            let _ = Command::new("kill").args(["-KILL", pid.trim()]).status();
            unheard.push(signal);
        }
    }
    assert_eq!(
        unheard,
        Vec::<&str>::new(),
        "the supervisor took SIGTERM at its starter's end by each signal"
    );
}
