//! The worker build against a test checkout whose Cargo is
//! `testdata/fake-cargo`: build provenance, lockfile pinning, the refusal
//! of a missing lockfile, and the exit code of each build failure.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};

use super::{Archive, Built, Error, Invalid, archive, build, publish};
use crate::exit::{Exit, Sim};
use crate::record::Digest;
use crate::step::{Outcome, Step};
use crate::store::fixture::{Case, processes, scripted as stepped};
use crate::store::{Refusal, Unreadable};
use crate::sys;

fn cargo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/fake-cargo")
}

const LOCATED: &str = "locate-project --workspace --message-format json";
const BUILT: &str = "test -p kestrike --test sim_worker --no-run --locked \
     --message-format=json-render-diagnostics --quiet";

/// Runs git in `dir` under no global or system configuration, signing
/// and hooks off.
fn git(dir: &Path, args: &[&str]) -> String {
    let ran = Command::new("git")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(["-c", "user.name=test", "-c", "user.email=test@example.com"])
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git runs");
    assert!(ran.status.success(), "git {args:?}: {ran:?}");
    String::from_utf8(ran.stdout)
        .expect("git prints UTF-8")
        .trim()
        .to_owned()
}

/// A test checkout with a workspace manifest, a lockfile, notes, the
/// native build's install record and link plan, and a worker executable
/// copied from the host, committed when `commit`.
fn checkout(case: &Case, commit: bool) -> PathBuf {
    let dir = case.root.join("checkout");
    for (path, bytes) in [
        ("Cargo.toml", "[workspace]\n"),
        ("Cargo.lock", "version = 4\n"),
        ("notes", "notes\n"),
        ("install/native", "install record\n"),
        ("out/link-plan.txt", "system uuid\n"),
    ] {
        let path = dir.join(path);
        fs::create_dir_all(path.parent().expect("it has a parent")).expect("it is made");
        fs::write(path, bytes).expect("it is written");
    }
    fs::copy("/usr/bin/true", dir.join("worker")).expect("the worker is copied");
    git(&dir, &["init", "-q"]);
    if commit {
        git(&dir, &["add", "."]);
        git(&dir, &["commit", "-qm", "fixture"]);
    }
    dir
}

/// Runs `op` in `dir` on a thread with its own working directory.
fn in_checkout<T: Send>(dir: &Path, op: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                sys::private_fs(0o022).expect("the thread gets its own working directory");
                std::env::set_current_dir(dir).expect("the working directory changes");
                op()
            })
            .join()
            .expect("the checkout thread finishes")
    })
}

/// Runs the build in `dir`.
fn built_in(dir: &Path) -> Result<Built, Error> {
    in_checkout(dir, || build(&cargo()))
}

/// The Cargo calls the fake recorded, in order.
fn calls(dir: &Path) -> Vec<String> {
    match fs::read_to_string(dir.join(".git/calls")) {
        Ok(calls) => calls.lines().map(str::to_owned).collect(),
        Err(why) if why.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(why) => panic!("the call log is unreadable: {why}"),
    }
}

/// The scripted Cargo logs the directory each call starts in to
/// `.git/directories`, changes to `dir`, logs the call's arguments to
/// `.git/started` and runs `script`. Where the shell reaches `exec`, the
/// stand-in inherits the shell's working directory.
fn scripted(dir: &Path, script: &str) -> PathBuf {
    let tool = dir.join(".git/scripted-cargo");
    let stand_in = cargo();
    let text = format!(
        "#!/bin/sh\npwd -P >> '{dir}/.git/directories'\ncd '{dir}'\necho \"$*\" >> \
         .git/started\n{script}\nexec '{}' \"$@\"\n",
        stand_in.display(),
        dir = dir.display(),
    );
    fs::write(&tool, text).expect("the tool is written");
    fs::set_permissions(&tool, fs::Permissions::from_mode(0o700)).expect("it is executable");
    tool
}

/// Every call the [`scripted`] Cargo of `dir` received, in order.
fn started(dir: &Path) -> Vec<String> {
    let started = fs::read_to_string(dir.join(".git/started")).expect("the calls are recorded");
    started.lines().map(str::to_owned).collect()
}

/// The physical directory each call of the [`scripted`] Cargo of `dir`
/// started in, in order.
fn directories(dir: &Path) -> Vec<PathBuf> {
    let logged =
        fs::read_to_string(dir.join(".git/directories")).expect("the directories are recorded");
    logged.lines().map(PathBuf::from).collect()
}

/// A link counts as an entry whether or not its target exists.
fn absent(path: &Path) -> bool {
    matches!(fs::symlink_metadata(path), Err(why) if why.kind() == io::ErrorKind::NotFound)
}

fn replying(dir: &Path, reply: &[u8]) -> PathBuf {
    fs::write(dir.join(".git/location"), reply).expect("the reply is written");
    scripted(
        dir,
        "if [ \"$1\" = locate-project ]; then cat .git/location; exit; fi",
    )
}

fn rooted(reply: &[u8], root: &[u8]) -> Vec<u8> {
    let mut rooted = Vec::new();
    let mut rest = reply;
    while let Some(at) = rest.windows(4).position(|window| window == b"ROOT") {
        rooted.extend_from_slice(&rest[..at]);
        rooted.extend_from_slice(root);
        rest = &rest[at + 4..];
    }
    rooted.extend_from_slice(rest);
    rooted
}

fn shown(reply: &[u8]) -> String {
    let reply = String::from_utf8_lossy(reply);
    let kept: String = reply.chars().take(256).collect();
    let mark = if kept.len() < reply.len() { "..." } else { "" };
    format!("{kept:?}{mark}")
}

fn shown_path(path: &Path) -> String {
    let path = path.to_str().expect("UTF-8");
    let kept: String = path.chars().take(256).collect();
    let mark = if kept.len() < path.len() { "..." } else { "" };
    format!("{kept}{mark}")
}

fn unlocated(printed: &str) -> String {
    format!(
        "cargo locate-project printed {printed}, and the archive build takes one JSON object \
         whose `root` starts at `/` and ends in `/Cargo.toml`"
    )
}

/// A build of a clean checkout records its revision, a clean state, the
/// locked build command, the host target, the native install record and
/// link plan digests, the executable Cargo names and the lockfile's exact
/// bytes, and runs the compiler whose version it records. An untracked
/// file is counted and leaves the checkout clean; a tracked change makes
/// it dirty.
#[test]
fn a_build_records_its_revision_dirty_state_lockfile_and_native_identity() {
    let _processes = processes();
    let case = Case::new();
    let dir = checkout(&case, true);
    let built = built_in(&dir).expect("the build succeeds");
    let provenance = &built.provenance;
    assert_eq!(
        provenance.revision.as_str(),
        git(&dir, &["rev-parse", "HEAD"])
    );
    assert!(!provenance.dirty);
    assert_eq!(provenance.untracked, 0);
    assert_eq!(built.lock, b"version = 4\n");
    assert_eq!(built.executable, dir.join("worker"));
    let command = provenance.command.as_str();
    assert_eq!(command, BUILT);
    assert_eq!(calls(&dir), [command]);
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".to_owned());
    let ran = fs::read_to_string(dir.join(".git/rustc")).expect("the build recorded RUSTC");
    assert_eq!(ran.trim(), format!("RUSTC={rustc}"));
    let target = match std::env::var("CARGO_BUILD_TARGET") {
        Ok(target) if target != "host-tuple" => target,
        _ => {
            let host = Command::new(&rustc)
                .arg("-vV")
                .output()
                .expect("rustc runs");
            let host = String::from_utf8(host.stdout).expect("rustc prints UTF-8");
            let host = host.lines().find_map(|line| line.strip_prefix("host: "));
            host.expect("rustc names its host").to_owned()
        }
    };
    assert_eq!(provenance.target.as_str(), target);
    assert_eq!(
        fs::read_to_string(dir.join(".git/target"))
            .expect("effective target recorded")
            .trim(),
        target
    );
    assert_eq!(
        fs::read_to_string(dir.join(".git/lockfile"))
            .expect("lockfile recorded")
            .trim(),
        dir.join("Cargo.lock").display().to_string()
    );
    assert_eq!(
        provenance.native.package.as_str(),
        format!("path+file://{}/native-owner#0.1.0", dir.display())
    );
    assert_eq!(provenance.native.install_record.as_str(), "native");
    assert_eq!(
        provenance.native.install_record_sha256,
        Digest::of(b"the record the build read\n")
    );
    assert_eq!(
        provenance.native.link_plan_sha256,
        Digest::of(b"system uuid\n")
    );
    assert!(provenance.cargo.as_str().starts_with("cargo 1.0.0"));
    assert!(provenance.toolchain.as_str().starts_with("rustc "));
    let mut vars: Vec<_> = std::env::vars_os().collect();
    vars.retain(|(name, _)| {
        name != "RUSTC" && name != "CARGO_BUILD_TARGET" && name != "CARGO_RESOLVER_LOCKFILE_PATH"
    });
    vars.extend([
        (OsString::from("RUSTC"), OsString::from(&rustc)),
        (
            OsString::from("CARGO_BUILD_TARGET"),
            OsString::from(&target),
        ),
        (
            OsString::from("CARGO_RESOLVER_LOCKFILE_PATH"),
            dir.join("Cargo.lock").into_os_string(),
        ),
    ]);
    let environment = super::build::environment(vars.into_iter()).expect("it is recorded");
    assert_eq!(provenance.environment, environment);
    fs::write(dir.join("extra"), "x").expect("it is written");
    let untracked = built_in(&dir).expect("the build succeeds").provenance;
    assert!(
        !untracked.dirty,
        "an untracked file alone leaves the checkout clean"
    );
    assert_eq!(untracked.untracked, 1);
    fs::write(dir.join("Cargo.toml"), "[workspace]\nmembers = []\n").expect("it is edited");
    let dirty = built_in(&dir).expect("the build succeeds").provenance;
    assert!(dirty.dirty);
    assert_eq!(dirty.untracked, 1);
}

/// The build requires `Cargo.lock` at the workspace root. On violation, the
/// build returns `Error::Build`, exit 3, with the lockfile's path in the
/// reason. The refusal comes before Cargo generates `Cargo.lock` or
/// compiles the workspace.
#[test]
fn a_missing_lockfile_refuses_the_build_and_resolves_none() {
    let _processes = processes();
    for (state, commit, link) in [
        ("no entry", true, None),
        ("a dangling link", true, Some("absent")),
        ("no entry and no revision", false, None),
    ] {
        let case = Case::new();
        let dir = checkout(&case, commit);
        let lockfile = dir.join("Cargo.lock");
        fs::remove_file(&lockfile).expect("it is removed");
        if let Some(target) = link {
            std::os::unix::fs::symlink(target, &lockfile).expect("it is linked");
        }
        let output = case.root.join("archive");
        let tool = scripted(&dir, "");
        let refused = in_checkout(&dir, || archive(&tool, &output).map(drop)).err();
        let Some(error @ Error::Build(reason)) = &refused else {
            panic!("{state}: the build returns Error::Build: {refused:?}");
        };
        for words in [
            shown_path(&lockfile).as_str(),
            "resolves none",
            "restore the tracked file",
            "put in place the lockfile",
        ] {
            assert!(reason.contains(words), "{state}: {words:?} in {reason}");
        }
        let named = format!(
            "the workspace lockfile {} is absent or a dangling link, ",
            shown_path(&lockfile)
        );
        assert!(reason.starts_with(&named), "{state}: {reason}");
        assert_eq!(Exit::Sim(error.exit()).code(), 3, "{state}: {error}");
        assert!(
            absent(&dir.join(".git/calls")),
            "{state}: the stand-in Cargo recorded a call: {:?}",
            calls(&dir)
        );
        assert_eq!(started(&dir), ["-V", LOCATED], "{state}");
        match link {
            None => assert!(absent(&lockfile), "{state}: an entry stands at the path"),
            Some(target) => {
                let linked = fs::read_link(&lockfile).expect("the link stands");
                assert_eq!(linked, Path::new(target), "{state}");
                assert!(absent(&dir.join(target)), "{state}: the target is written");
            }
        }
        assert!(absent(&output), "{state}: the output is written");
    }
}

/// Workspace discovery requires one absolute manifest path.
#[test]
fn a_malformed_workspace_location_refuses_the_build() {
    let _processes = processes();
    for flag in [
        "relative-manifest",
        "two-manifests",
        "array-manifest",
        "slashed-manifest",
    ] {
        let case = Case::new();
        let dir = checkout(&case, true);
        fs::write(dir.join(".git").join(flag), "").expect("the flag is set");
        let reply = Command::new(cargo())
            .args(["locate-project", "--workspace", "--message-format", "json"])
            .current_dir(&dir)
            .output()
            .expect("the stand-in runs");
        assert!(reply.status.success(), "{flag}: {reply:?}");
        let printed = shown(&reply.stdout);
        let tool = scripted(&dir, "");
        let failed = in_checkout(&dir, || build(&tool)).expect_err(flag);
        assert!(
            matches!(&failed, Error::Build(why) if *why == unlocated(&printed)),
            "{flag}: {failed}"
        );
        assert_eq!(failed.exit(), Sim::BuildFailure, "{flag}: {failed}");
        assert!(calls(&dir).is_empty(), "{flag}: {:?}", calls(&dir));
        assert_eq!(started(&dir), ["-V", LOCATED], "{flag}");
    }
    for reply in [
        &b"{\"root\":\"./Cargo.toml\"}\n"[..],
        b"{\"root\":\"ROOT/workspace-Cargo.toml\"}\n",
        b"{\"root\":\"ROOT/Cargo.toml.bak\"}\n",
        b"{\"root\":\"/elsewhere/Cargo.toml\",\"root\":\"ROOT/Cargo.toml\"}\n",
        b"{\"root\":\"ROOT/Cargo.toml\"} word\n",
        b"{\"root\":\"ROOT/\xff/Cargo.toml\"}\n",
        b"\xc2\xa0{\"root\":\"ROOT/Cargo.toml\"}\n",
        b"{\"root\":\"ROOT/Cargo.toml\"}\xc2\xa0\n",
        b"{\"root\":\"ROOT/Cargo.toml\"}\xe2\x80\xa8",
        b"\x0c{\"root\":\"ROOT/Cargo.toml\"}\n",
        b"{\"extra\":\"\xff\",\"root\":\"ROOT/Cargo.toml\"}\n",
        b"{\"root\":\"ROOT/Cargo.toml\",\"extra\":\"\xff\xfe\"}\n",
        b"{\"extra\":[[[[\"\xc0\xaf\"]]]],\"root\":\"ROOT/Cargo.toml\"}\n",
        b"{\"extra\":{\"\xff\":1},\"root\":\"ROOT/Cargo.toml\"}\n",
        b"{\"root\":\"ROOT/Cargo.toml\"\n",
    ] {
        let case = Case::new();
        let dir = checkout(&case, true);
        let reply = rooted(reply, dir.as_os_str().as_bytes());
        let printed = shown(&reply);
        let lossy = dir.join("\u{fffd}");
        fs::create_dir(&lossy).expect("it is made");
        fs::write(lossy.join("Cargo.lock"), "version = 4\n").expect("it is written");
        let tool = replying(&dir, &reply);
        let failed = in_checkout(&dir, || build(&tool)).expect_err(&printed);
        assert!(
            matches!(&failed, Error::Build(why) if *why == unlocated(&printed)),
            "{printed}: {failed}"
        );
        assert_eq!(failed.exit(), Sim::BuildFailure, "{printed}: {failed}");
        assert_eq!(started(&dir), ["-V", LOCATED], "{printed}");
    }
}

#[test]
fn a_long_malformed_workspace_location_is_printed_to_a_bound() {
    let _processes = processes();
    let case = Case::new();
    let dir = checkout(&case, true);
    let replies = [
        (
            "x".repeat(257).into_bytes(),
            format!("\"{}\"...", "x".repeat(256)),
        ),
        (
            "x".repeat(256).into_bytes(),
            format!("\"{}\"", "x".repeat(256)),
        ),
        (
            "\u{e9}".repeat(257).into_bytes(),
            format!("\"{}\"...", "\u{e9}".repeat(256)),
        ),
        (
            "\u{e9}".repeat(256).into_bytes(),
            format!("\"{}\"", "\u{e9}".repeat(256)),
        ),
        (
            [&[b'x'; 255][..], b"\xff"].concat(),
            format!("\"{}\u{fffd}\"", "x".repeat(255)),
        ),
    ];
    for (reply, printed) in replies {
        let tool = replying(&dir, &reply);
        let failed = in_checkout(&dir, || build(&tool)).expect_err("a reply that is no JSON");
        assert!(
            matches!(&failed, Error::Build(why) if *why == unlocated(&printed)),
            "{printed}: {failed}"
        );
        assert_eq!(started(&dir), ["-V", LOCATED], "{printed}");
        fs::remove_file(dir.join(".git/started")).expect("the call log is removed");
    }
}

/// A location probe's nonzero exit takes precedence over a valid reply:
/// `build` returns `Error::Build` naming the exit status before opening
/// the lockfile or invoking the build command.
#[test]
fn a_valid_location_reply_of_a_probe_that_exits_nonzero_refuses_the_build() {
    let _processes = processes();
    let case = Case::new();
    let dir = checkout(&case, true);
    let reply = rooted(
        b"{\"root\":\"ROOT/Cargo.toml\"}\n",
        dir.as_os_str().as_bytes(),
    );
    fs::write(dir.join(".git/location"), reply).expect("the reply is written");
    let probe = |code: u8| {
        let tool = scripted(
            &dir,
            &format!("if [ \"$1\" = locate-project ]; then cat .git/location; exit {code}; fi"),
        );
        let (built, reached) = in_checkout(&dir, || stepped([], || build(&tool)));
        (tool, built.expect("the build returns"), reached)
    };
    let (_, built, reached) = probe(0);
    built.expect("a zero exit builds");
    assert_eq!(
        reached[..3],
        [Step::Open, Step::Stat, Step::Read],
        "a zero exit's build reads the lock first: {reached:?}"
    );
    assert_eq!(started(&dir), ["-V", LOCATED, BUILT]);
    fs::remove_file(dir.join(".git/started")).expect("the log is removed");
    let (tool, built, reached) = probe(101);
    let failed = built.expect_err("a nonzero exit refuses the build");
    let exited = ExitStatus::from_raw(101 << 8);
    let reason = format!("{:?} exited {exited}", tool.as_os_str());
    assert!(
        matches!(&failed, Error::Build(why) if *why == reason),
        "{failed}"
    );
    assert_eq!(failed.exit(), Sim::BuildFailure, "{failed}");
    assert!(
        reached.is_empty(),
        "a nonzero exit's build reaches no step, the lock's read among them: {reached:?}"
    );
    assert_eq!(started(&dir), ["-V", LOCATED]);
}

/// `build` requires valid UTF-8 throughout the location reply, including
/// in extra members.
#[test]
fn an_extra_member_s_bytes_alone_decide_a_location_reply_under_one_root() {
    let _processes = processes();
    let case = Case::new();
    let dir = checkout(&case, true);
    let root = dir.as_os_str().as_bytes();
    let accepted = rooted(
        b"{\"extra\":\"\xc3\xa9\",\"root\":\"ROOT/Cargo.toml\"}\n",
        root,
    );
    let refused = rooted(
        b"{\"extra\":\"\xa9\xc3\",\"root\":\"ROOT/Cargo.toml\"}\n",
        root,
    );
    let tool = replying(&dir, &refused);
    let failed = in_checkout(&dir, || build(&tool)).expect_err("the reply is outside UTF-8");
    let printed = shown(&refused);
    assert!(
        matches!(&failed, Error::Build(why) if *why == unlocated(&printed)),
        "{printed}: {failed}"
    );
    assert_eq!(failed.exit(), Sim::BuildFailure, "{failed}");
    assert_eq!(started(&dir), ["-V", LOCATED]);
    let tool = replying(&dir, &accepted);
    let built = in_checkout(&dir, || build(&tool)).expect("the reply is UTF-8");
    assert_eq!(built.lock, b"version = 4\n");
    assert_eq!(
        fs::read(dir.join(".git/lockfile")).expect("the lock path is recorded"),
        [dir.join("Cargo.lock").as_os_str().as_bytes(), b"\n"].concat()
    );
    assert_eq!(started(&dir), ["-V", LOCATED, "-V", LOCATED, BUILT]);
}

#[test]
fn a_long_lockfile_path_is_shown_to_the_bound_of_a_located_reply() {
    let _processes = processes();
    let case = Case::new();
    let dir = checkout(&case, true);
    let cut = |root: &Path| {
        let path = root.join("Cargo.lock").to_str().expect("UTF-8").to_owned();
        assert!(
            path.chars().count() > 256,
            "premise: {path} passes the bound"
        );
        let kept: String = path.chars().take(256).collect();
        assert!(kept.len() > 256, "premise: a cut by bytes keeps other text");
        (path, format!("{kept}..."))
    };
    let deep = Path::new("/")
        .join("\u{e9}".repeat(100))
        .join("\u{e8}".repeat(100))
        .join("\u{ea}".repeat(100));
    let top = Path::new("/").join("\u{e9}".repeat(100));
    assert!(absent(&top), "premise: {} is absent", top.display());
    let long = Path::new("/")
        .join("\u{e9}".repeat(150))
        .join("\u{e8}".repeat(100));
    assert_eq!(
        fs::File::open(long.join("Cargo.lock"))
            .map_err(|error| error.raw_os_error())
            .err(),
        Some(Some(libc::ENAMETOOLONG)),
        "premise: a name of 300 bytes fails its lookup"
    );
    let unreadable = Unreadable::Io(io::Error::from_raw_os_error(libc::ENAMETOOLONG));
    let (deep_path, deep_cut) = cut(&deep);
    let (long_path, long_cut) = cut(&long);
    let legs = [
        (
            deep,
            deep_path,
            format!("the workspace lockfile {deep_cut} is absent or a dangling link, "),
        ),
        (
            long,
            long_path,
            format!("the lockfile {long_cut} is unreadable: {unreadable}"),
        ),
    ];
    for (root, path, reason) in legs {
        let reply = [
            &b"{\"root\":\""[..],
            root.join("Cargo.toml").as_os_str().as_bytes(),
            b"\"}\n",
        ]
        .concat();
        let tool = replying(&dir, &reply);
        let failed = in_checkout(&dir, || build(&tool)).expect_err(&reason);
        assert!(
            matches!(&failed, Error::Build(why)
                if why.starts_with(&reason) && !why.contains(&path)),
            "{reason}: {failed}"
        );
        assert_eq!(failed.exit(), Sim::BuildFailure, "{failed}");
        assert_eq!(started(&dir), ["-V", LOCATED], "{reason}");
        fs::remove_file(dir.join(".git/started")).expect("the call log is removed");
    }
}

#[test]
fn a_workspace_location_outside_ascii_pins_the_lock_beside_it() {
    let _processes = processes();
    for reply in [
        &b"{\"root\":\"ROOT/Cargo.toml\"}\n"[..],
        b"{\"extra\":{\"more\":[\"\xc3\xa9\",1,null]},\"root\":\"ROOT/Cargo.toml\",\"last\":true}\n",
        b" \t\n\r{\"root\":\"ROOT/Cargo.toml\"}\n",
    ] {
        let case = Case::new();
        let dir = checkout(&case, true);
        let workspace = case.root.join("d\u{e9}p\u{f4}t");
        fs::create_dir(&workspace).expect("the workspace root is made");
        let lockfile = workspace.join("Cargo.lock");
        fs::write(&lockfile, "version = 4\n# beside the manifest\n").expect("it is written");
        let reply = rooted(reply, workspace.as_os_str().as_bytes());
        let label = String::from_utf8_lossy(&reply).into_owned();
        let tool = replying(&dir, &reply);
        let built = in_checkout(&dir, || build(&tool)).expect(&label);
        assert_eq!(built.lock, b"version = 4\n# beside the manifest\n", "{label}");
        assert_eq!(
            fs::read(dir.join(".git/lockfile")).expect("lockfile recorded"),
            [lockfile.as_os_str().as_bytes(), b"\n"].concat(),
            "{label}"
        );
        assert_eq!(calls(&dir).len(), 1, "{label}");
    }
}

/// The build pins a regular lockfile of at most 16 MiB, or a link to one,
/// by its bytes. On a larger file, a directory or a link loop, the build
/// returns `Error::Build` with the exit `Sim::BuildFailure` before Cargo
/// compiles the workspace.
#[test]
fn a_lockfile_is_pinned_through_a_link_and_up_to_its_bound() {
    type Arrange = fn(&Path) -> Option<Vec<u8>>;
    let states: [(&str, Arrange); 6] = [
        ("an empty file", |lockfile| {
            fs::write(lockfile, b"").expect("it is written");
            Some(Vec::new())
        }),
        ("a link to a regular file", |lockfile| {
            let bytes = b"version = 4\nlinked\n".to_vec();
            fs::write(lockfile.with_file_name("linked"), &bytes).expect("it is written");
            std::os::unix::fs::symlink("linked", lockfile).expect("it is linked");
            Some(bytes)
        }),
        ("a file of 16 MiB", |lockfile| {
            let bytes = vec![b'#'; 16 << 20];
            fs::write(lockfile, &bytes).expect("it is written");
            Some(bytes)
        }),
        ("a file of 16 MiB and one byte", |lockfile| {
            fs::write(lockfile, vec![b'#'; (16 << 20) + 1]).expect("it is written");
            None
        }),
        ("a directory", |lockfile| {
            fs::create_dir(lockfile).expect("it is made");
            None
        }),
        ("a link loop", |lockfile| {
            std::os::unix::fs::symlink("Cargo.lock", lockfile).expect("it is linked");
            None
        }),
    ];
    let _processes = processes();
    for (state, arrange) in states {
        let case = Case::new();
        let dir = checkout(&case, true);
        let lockfile = dir.join("Cargo.lock");
        fs::remove_file(&lockfile).expect("it is removed");
        let pinned = arrange(&lockfile);
        let tool = scripted(&dir, "");
        match (pinned, in_checkout(&dir, || build(&tool))) {
            (Some(bytes), Ok(built)) => {
                assert!(built.lock == bytes, "{state}: the build pins other bytes");
                assert_eq!(calls(&dir).len(), 1, "{state}");
                assert_eq!(started(&dir), ["-V", LOCATED, BUILT], "{state}");
                assert_eq!(
                    fs::read(dir.join(".git/lockfile")).expect("the lock path is recorded"),
                    [lockfile.as_os_str().as_bytes(), b"\n"].concat(),
                    "{state}: the build names the workspace root's lockfile to Cargo"
                );
            }
            (None, Err(error)) => {
                let path = shown_path(&lockfile);
                assert!(
                    matches!(&error, Error::Build(why)
                        if why.contains(&path) && why.contains("is unreadable")),
                    "{state}: {error}"
                );
                let named = format!("the lockfile {path} is unreadable: ");
                assert!(error.to_string().contains(&named), "{state}: {error}");
                assert_eq!(error.exit(), Sim::BuildFailure, "{state}: {error}");
                assert!(
                    absent(&dir.join(".git/calls")),
                    "{state}: {:?}",
                    calls(&dir)
                );
                assert_eq!(started(&dir), ["-V", LOCATED], "{state}");
            }
            (pinned, built) => panic!(
                "{state}: {:?} bytes to pin, the build returns {:?}",
                pinned.map(|bytes| bytes.len()),
                built.map(|built| built.lock.len())
            ),
        }
    }
}

/// In a workspace member directory, the build pins the workspace root's
/// `Cargo.lock` even when the member has its own. Where the root holds
/// none, the build returns `Error::Build` and Cargo compiles nothing.
#[test]
fn a_build_in_a_member_directory_pins_the_lockfile_of_the_workspace_root() {
    let _processes = processes();
    let case = Case::new();
    let dir = checkout(&case, true);
    let lockfile = dir.join("Cargo.lock");
    let member = dir.join("member");
    fs::create_dir(&member).expect("it is made");
    fs::write(member.join("Cargo.lock"), "version = 3\n").expect("it is written");
    let tool = scripted(&dir, "");
    let built = in_checkout(&member, || build(&tool)).expect("the build succeeds");
    assert_eq!(built.lock, b"version = 4\n");
    assert_eq!(
        fs::read_to_string(dir.join(".git/lockfile"))
            .expect("lockfile recorded")
            .trim(),
        lockfile.display().to_string()
    );
    fs::remove_file(&lockfile).expect("it is removed");
    let refused = in_checkout(&member, || build(&tool)).expect_err("the root holds no lockfile");
    let path = shown_path(&lockfile);
    assert!(
        matches!(&refused, Error::Build(why) if why.contains(&path) && why.contains("resolves none")),
        "{refused}"
    );
    assert_eq!(
        started(&dir),
        [
            "-V",
            LOCATED,
            built.provenance.command.as_str(),
            "-V",
            LOCATED
        ],
        "the refused build starts the two probes alone"
    );
    assert_eq!(
        fs::read(member.join("Cargo.lock")).expect("it reads"),
        b"version = 3\n"
    );
    let member = member.canonicalize().expect("the member resolves");
    assert_eq!(
        directories(&dir),
        [member.as_path(); 5],
        "each call of both builds, the location probe among them, starts in the member \
         directory"
    );
}

#[test]
fn a_lockfile_removed_during_the_build_is_incomplete() {
    let _processes = processes();
    let case = Case::new();
    let dir = checkout(&case, true);
    let tool = scripted(&dir, "[ \"$1\" = test ] && rm Cargo.lock");
    let failed = in_checkout(&dir, || build(&tool)).expect_err("the lockfile is removed");
    assert!(
        matches!(&failed, Error::Incomplete(why) if why.contains("lockfile changed")),
        "{failed}"
    );
    assert_eq!(failed.exit(), Sim::Incomplete, "{failed}");
    assert_eq!(calls(&dir).len(), 1);
    assert_eq!(started(&dir), ["-V", LOCATED, BUILT]);
}

/// If the build exits nonzero after removing `Cargo.lock`, `Error::Build`
/// takes precedence over `Error::Incomplete`.
#[test]
fn a_failed_build_that_removes_the_lockfile_is_a_build_failure() {
    let _processes = processes();
    let case = Case::new();
    let dir = checkout(&case, true);
    fs::write(dir.join(".git/fail"), "").expect("the flag is set");
    let tool = scripted(&dir, "[ \"$1\" = test ] && rm Cargo.lock");
    let failed = in_checkout(&dir, || build(&tool)).expect_err("the build fails");
    let exited = ExitStatus::from_raw(101 << 8);
    assert!(
        matches!(&failed, Error::Build(why) if *why == format!("the build exited {exited}")),
        "{failed}"
    );
    assert_eq!(Exit::Sim(failed.exit()).code(), 3, "{failed}");
    assert!(
        absent(&dir.join("Cargo.lock")),
        "the build removed the lockfile"
    );
    assert_eq!(started(&dir), ["-V", LOCATED, BUILT]);
}

#[test]
fn a_lockfile_whose_status_query_reports_enoent_is_unreadable_before_and_after_the_build() {
    let _processes = processes();
    let case = Case::new();
    let dir = checkout(&case, true);
    let lockfile = dir.join("Cargo.lock");
    let tool = scripted(&dir, "");
    let (built, clean) = in_checkout(&dir, || stepped([], || build(&tool)));
    built
        .expect("the build returns")
        .expect("the unscripted build succeeds");
    assert_eq!(clean[..3], [Step::Open, Step::Stat, Step::Read]);
    let last = clean.iter().rposition(|step| *step == Step::Read);
    let last = last.expect("the lock is read after the build");
    assert_eq!(clean[last - 2..=last], [Step::Open, Step::Stat, Step::Read]);
    fs::remove_file(dir.join(".git/started")).expect("the call log is removed");
    let faulted = |at: usize| {
        let fault = [(at, Outcome::Errno(libc::ENOENT))];
        let (built, reached) = in_checkout(&dir, || stepped(fault, || build(&tool)));
        let failed = built
            .expect("the build returns")
            .expect_err("the query fails");
        let calls = started(&dir);
        fs::remove_file(dir.join(".git/started")).expect("the call log is removed");
        (failed, reached, calls)
    };
    let (before, reached, calls) = faulted(1);
    let named = format!("the lockfile {} is unreadable: ", shown_path(&lockfile));
    assert!(
        matches!(&before, Error::Build(why) if why.starts_with(&named)),
        "{before}"
    );
    assert_eq!(before.exit(), Sim::BuildFailure, "{before}");
    assert_eq!(reached, [Step::Open, Step::Stat]);
    assert_eq!(calls, ["-V", LOCATED]);
    let (after, reached, calls) = faulted(last - 1);
    assert!(
        matches!(&after, Error::Incomplete(why)
            if why.starts_with("the lockfile is unreadable after the build: ")),
        "{after}"
    );
    assert_eq!(after.exit(), Sim::Incomplete, "{after}");
    assert_eq!(reached, clean[..last]);
    assert_eq!(calls, ["-V", LOCATED, BUILT]);
}

/// A changed lockfile or checkout status row, including a clean file edited in an already dirty checkout, a
/// lockfile replaced by a directory and a reported worker that is missing
/// refuse publication as incomplete, exit 4; a failed build, a checkout
/// with no revision, a build that reports no native identity, one naming
/// no install or output directory, two identities or one install twice,
/// one that compiles the supervisor into the worker, one reporting no or
/// two worker executables, one printing a truncated message and one
/// printing output that is not UTF-8 are build failures, exit 3, each for
/// its own reason, and a checkout with no revision starts no build.
#[test]
fn each_build_failure_exits_with_its_class() {
    let _processes = processes();
    for (flag, exit, reason) in [
        ("relock", Sim::Incomplete, "lockfile changed"),
        ("edit", Sim::Incomplete, "status changed"),
        ("lockdir", Sim::Incomplete, "unreadable after the build"),
        ("no-exe", Sim::Incomplete, "worker is unreadable"),
        ("fail", Sim::BuildFailure, "the build exited"),
        ("no-native", Sim::BuildFailure, "unidentified"),
        ("partial-native", Sim::BuildFailure, "unidentified"),
        ("no-out-dir", Sim::BuildFailure, "malformed message"),
        ("no-package", Sim::BuildFailure, "malformed message"),
        ("nameless-install", Sim::BuildFailure, "unidentified"),
        ("no-install-digest", Sim::BuildFailure, "unidentified"),
        ("short-install-digest", Sim::BuildFailure, "unidentified"),
        ("two-install-digests", Sim::BuildFailure, "unidentified"),
        ("no-install", Sim::Incomplete, "status changed"),
        ("no-plan", Sim::Incomplete, "unreadable"),
        ("other-plan", Sim::Incomplete, "another link plan"),
        ("no-plan-digest", Sim::BuildFailure, "unidentified"),
        ("short-plan-digest", Sim::BuildFailure, "unidentified"),
        ("two-plan-digests", Sim::BuildFailure, "unidentified"),
        ("unrevise", Sim::Incomplete, "no revision"),
        ("bad-env", Sim::BuildFailure, "malformed message"),
        ("bad-target", Sim::BuildFailure, "malformed message"),
        ("bad-profile", Sim::BuildFailure, "malformed message"),
        ("bad-kind", Sim::BuildFailure, "malformed message"),
        ("repeated-name", Sim::BuildFailure, "malformed message"),
        ("two-natives", Sim::BuildFailure, "more than one native"),
        ("two-installs", Sim::BuildFailure, "more than one native"),
        ("contract", Sim::BuildFailure, "compiles the supervisor"),
        ("no-worker", Sim::BuildFailure, "no single worker"),
        ("two-workers", Sim::BuildFailure, "no single worker"),
        ("malformed", Sim::BuildFailure, "malformed message"),
        ("binary", Sim::BuildFailure, "not UTF-8"),
    ] {
        let case = Case::new();
        let dir = checkout(&case, true);
        fs::write(dir.join(".git").join(flag), "").expect("the flag is set");
        let failed = built_in(&dir).expect_err(flag);
        assert_eq!(failed.exit(), exit, "{flag}: {failed}");
        assert!(failed.to_string().contains(reason), "{flag}: {failed}");
        assert_eq!(calls(&dir).len(), 1, "{flag}");
    }
    let case = Case::new();
    let dir = checkout(&case, true);
    fs::write(dir.join("Cargo.toml"), "[workspace]\nmembers = []\n").expect("it is edited");
    fs::write(dir.join(".git/edit-notes"), "").expect("the flag is set");
    let failed = built_in(&dir).expect_err("a dirty checkout changes");
    assert_eq!(failed.exit(), Sim::Incomplete, "{failed}");
    assert!(failed.to_string().contains("status changed"), "{failed}");
    let case = Case::new();
    let dir = checkout(&case, false);
    let failed = built_in(&dir).expect_err("the checkout has no revision");
    assert!(
        matches!(&failed, Error::Build(why) if why.contains("no revision")),
        "{failed}"
    );
    assert!(calls(&dir).is_empty());
}

#[test]
fn unsearchable_shared_and_existing_outputs_are_refused_before_the_build() {
    let _processes = processes();
    let case = Case::new();
    let dir = checkout(&case, true);
    let existing = super::publish_tests::published(&case);
    let before = fs::read(existing.join("build")).expect("it reads");
    let shared = case.root.join("shared");
    fs::create_dir(&shared).expect("the shared directory is made");
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o777)).expect("it is shared");
    let mut outputs: Vec<PathBuf> = [":", ";", "$"]
        .map(|special| case.root.join(format!("bad{special}archive")))
        .into();
    outputs.push(existing.clone());
    outputs.push(shared.join("archive"));
    for output in outputs {
        let refused = in_checkout(&dir, || archive(&cargo(), &output).map(drop))
            .expect_err("the output is refused");
        let invalid = matches!(
            refused,
            Error::Invalid(
                Invalid::Path(_) | Invalid::Exists | Invalid::Refused(Refusal::Ancestor(_))
            )
        );
        assert!(invalid, "{}: {refused}", output.display());
        assert_eq!(refused.exit(), Sim::Rejected);
        assert!(calls(&dir).is_empty(), "no build started");
    }
    assert!(!case.root.join("bad:archive").exists());
    assert!(!shared.join("archive").exists());
    assert_eq!(fs::read(existing.join("build")).expect("it reads"), before);
    let refused = publish(&existing, &super::publish_tests::built()).expect_err("it exists");
    assert!(
        matches!(refused, Error::Invalid(Invalid::Exists)),
        "{refused}"
    );
    let refused = publish(&shared.join("archive"), &super::publish_tests::built())
        .expect_err("its parent is shared");
    assert!(
        matches!(
            refused,
            Error::Invalid(Invalid::Refused(Refusal::Ancestor(_)))
        ),
        "{refused}"
    );
    assert!(!shared.join("archive").exists(), "no directory is created");
}

/// The build record keeps each build-affecting variable by name or
/// prefix, escaped to printable ASCII, and no other variable.
#[test]
fn the_build_affecting_environment_is_recorded_escaped() {
    let vars = [
        ("CARGO_BUILD_TARGET", "x86_64-unknown-linux-gnu"),
        ("CARGO_ENCODED_RUSTFLAGS", "--cfg\u{1f}x"),
        ("CARGO_HOME", "/home/user/.cargo"),
        ("CARGO_PROFILE_DEV_DEBUG", "0"),
        ("CARGO_UNSTABLE_BUILD_STD", "std"),
        ("KESTRIKE_SEED", "7"),
        ("HOME", "/home/user"),
        ("RUSTFLAGS", "-C \"quoted\""),
    ]
    .map(|(name, value)| (OsString::from(name), OsString::from(value)));
    let kept = super::build::environment(vars.into_iter()).expect("it is recorded");
    let kept: Vec<(&str, &str)> = kept
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    assert_eq!(
        kept,
        [
            ("CARGO_BUILD_TARGET", "x86_64-unknown-linux-gnu"),
            ("CARGO_ENCODED_RUSTFLAGS", "--cfg\\u{1f}x"),
            ("CARGO_PROFILE_DEV_DEBUG", "0"),
            ("CARGO_UNSTABLE_BUILD_STD", "std"),
            ("KESTRIKE_SEED", "7"),
            ("RUSTFLAGS", "-C \\\"quoted\\\""),
        ]
    );
}

/// An object name is 40 or 64 lowercase hexadecimal digits; another
/// length, an uppercase or other digit, and an empty name are refused.
#[test]
fn a_revision_has_the_shape_of_an_object_name() {
    assert!(super::build::revised(&"a".repeat(40)));
    assert!(super::build::revised(&"0".repeat(64)));
    for refused in [
        String::new(),
        "a".repeat(39),
        "a".repeat(41),
        "A".repeat(40),
        "g".repeat(40),
    ] {
        assert!(!super::build::revised(&refused), "{refused:?}");
    }
}

/// `archive` builds the checkout's worker and publishes it: the record
/// names the built executable's digest and the build's provenance, and
/// the archive verifies.
#[test]
fn an_archive_publishes_the_worker_its_build_reports() {
    let _processes = processes();
    let case = Case::new();
    let dir = checkout(&case, true);
    let output = case.root.join("archive");
    let mut archived =
        in_checkout(&dir, || archive(&cargo(), &output)).expect("the archive is published");
    let built = built_in(&dir).expect("the build succeeds");
    let worker = fs::read(dir.join("worker")).expect("it reads");
    assert_eq!(archived.record().executable, Digest::of(&worker));
    assert_eq!(archived.record().provenance, built.provenance);
    assert_eq!(fs::read(output.join("worker")).expect("it reads"), worker);
    archived.verify().map(drop).expect("it verifies");
    Archive::load(&output)
        .expect("it loads")
        .verify()
        .map(drop)
        .expect("it verifies after a load");
}

#[test]
fn cargo_receives_the_recorded_target_compiler_and_lockfile() {
    let _processes = processes();
    let case = Case::new();
    let dir = checkout(&case, true);
    let rustc = dir.join(".git/rustc-tool");
    fs::write(&rustc, "#!/bin/sh\ncase \"$1\" in -V) echo 'rustc fixture';; -vV) echo 'host: fixture-host';; esac\n").expect("compiler fixture written");
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&rustc, fs::Permissions::from_mode(0o700)).expect("fixture executable");
    for (requested, expected) in [
        ("explicit-target", "explicit-target"),
        ("host-tuple", "fixture-host"),
    ] {
        let mut vars: Vec<_> = std::env::vars_os().collect();
        vars.retain(|(name, _)| {
            name != "RUSTC"
                && name != "CARGO_BUILD_TARGET"
                && name != "CARGO_RESOLVER_LOCKFILE_PATH"
        });
        vars.extend([
            (OsString::from("RUSTC"), rustc.clone().into_os_string()),
            (
                OsString::from("CARGO_BUILD_TARGET"),
                OsString::from(requested),
            ),
            (
                OsString::from("CARGO_RESOLVER_LOCKFILE_PATH"),
                dir.join("elsewhere/Cargo.lock").into_os_string(),
            ),
        ]);
        let built =
            in_checkout(&dir, || super::build::build_with(&cargo(), vars)).expect("build succeeds");
        assert_eq!(built.provenance.target.as_str(), expected);
        assert_eq!(built.provenance.toolchain.as_str(), "rustc fixture");
        assert_eq!(
            fs::read_to_string(dir.join(".git/target"))
                .expect("target recorded")
                .lines()
                .last(),
            Some(expected)
        );
        assert_eq!(
            fs::read_to_string(dir.join(".git/lockfile"))
                .expect("lock recorded")
                .lines()
                .last(),
            Some(dir.join("Cargo.lock").to_str().expect("path UTF-8"))
        );
        assert_eq!(
            built
                .provenance
                .environment
                .get(&crate::record::Text::new("RUSTC").expect("text"))
                .expect("compiler env recorded")
                .as_str(),
            rustc.to_str().expect("path UTF-8")
        );
    }
}

#[test]
fn a_reedit_that_keeps_a_dirty_status_row_keeps_dirty_provenance() {
    let _processes = processes();
    let case = Case::new();
    let dir = checkout(&case, true);
    fs::write(dir.join("Cargo.toml"), "[workspace]\nmembers=[ ]\n").expect("initial edit");
    fs::write(dir.join(".git/edit"), "").expect("build edit flag");
    let built = built_in(&dir).expect("the status row stays modified");
    assert!(built.provenance.dirty);
    assert_eq!(
        fs::read_to_string(dir.join("Cargo.toml")).expect("changed content"),
        "[workspace]\nmembers = []\n"
    );
}

#[test]
fn archive_sigterm_at_the_build_seam_exits_five_and_leaves_no_record() {
    const CARGO: &str = "CAMPAIGN_TEST_INTERRUPTED_ARCHIVE_CARGO";
    const OUTPUT: &str = "CAMPAIGN_TEST_INTERRUPTED_ARCHIVE_OUTPUT";
    if let Some(cargo) = std::env::var_os(CARGO) {
        let output = PathBuf::from(std::env::var_os(OUTPUT).unwrap());
        sys::child_subreaper().unwrap();
        let error = archive(Path::new(&cargo), &output).unwrap_err();
        assert_eq!(error.exit(), Sim::Interrupted, "{error}");
        let group: u32 = fs::read_to_string(".git/build-entered")
            .unwrap()
            .parse()
            .unwrap();
        let grandchild: u32 = fs::read_to_string(".git/grandchild")
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while PathBuf::from(format!("/proc/{grandchild}")).exists() {
            while sys::reap_group(group).unwrap() {}
            assert!(
                std::time::Instant::now() < deadline,
                "archive grandchild survived cancellation"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        std::process::exit(i32::from(crate::exit::Exit::Sim(error.exit()).code()));
    }
    let _processes = processes();
    let case = Case::new();
    let dir = checkout(&case, true);
    let tool = dir.join(".git/interrupted-cargo");
    fs::write(&tool, format!("#!/bin/sh\nif [ \"$1\" = test ]; then sleep 90 & echo $! > .git/grandchild; printf '%s' \"$$\" > .git/build-entered; wait; fi\nexec '{}' \"$@\"\n", cargo().display())).unwrap();
    fs::set_permissions(&tool, fs::Permissions::from_mode(0o700)).unwrap();
    let output = case.root.join("interrupted-archive");
    sys::block_interruptions().unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "archive::build_tests::archive_sigterm_at_the_build_seam_exits_five_and_leaves_no_record", "--nocapture"])
        .current_dir(&dir).env(CARGO, &tool).env(OUTPUT, &output)
        .stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(90);
    while !dir.join(".git/build-entered").exists() {
        if child.try_wait().unwrap().is_some() {
            let result = child.wait_with_output().unwrap();
            panic!(
                "archive exited before build seam: {} {}",
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            );
        }
        assert!(
            std::time::Instant::now() < deadline,
            "build seam was unreached"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(
        Command::new("kill")
            .args(["-TERM", &child.id().to_string()])
            .output()
            .unwrap()
            .status
            .success()
    );
    let result = child.wait_with_output().unwrap();
    assert_eq!(
        result.status.code(),
        Some(5),
        "{} {}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(!output.join("build").exists());
    assert!(!output.exists());
}

#[test]
fn archive_signal_after_record_commit_returns_zero_and_keeps_a_verified_archive() {
    const OUTPUT: &str = "CAMPAIGN_TEST_COMMITTED_ARCHIVE_OUTPUT";
    if let Some(output) = std::env::var_os(OUTPUT) {
        let output = PathBuf::from(output);
        let observed = output.clone();
        let sent = std::rc::Rc::new(std::cell::Cell::new(false));
        let witness = sent.clone();
        crate::step::install(Some(crate::step::Script {
            observe: Some(Box::new(move |point| {
                if point == crate::step::Step::Check
                    && observed.join("build").is_file()
                    && !witness.get()
                {
                    witness.set(true);
                    sys::interrupt(libc::SIGTERM).unwrap();
                }
            })),
            ..crate::step::Script::default()
        }));
        let result = archive(&cargo(), &output);
        crate::step::install(None);
        let mut archived = result.unwrap();
        assert!(sent.get());
        archived.verify().map(drop).unwrap();
        assert_eq!(
            sys::interruption(std::time::Duration::ZERO).unwrap(),
            Some(libc::SIGTERM)
        );
        assert_eq!(fs::read_dir(output.join(".staging")).unwrap().count(), 0);
        std::process::exit(0);
    }
    let _processes = processes();
    let case = Case::new();
    let dir = checkout(&case, true);
    let output = case.root.join("committed-archive");
    sys::block_interruptions().unwrap();
    let result = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "archive::build_tests::archive_signal_after_record_commit_returns_zero_and_keeps_a_verified_archive", "--nocapture"])
        .current_dir(&dir).env(OUTPUT, &output).output().unwrap();
    assert_eq!(
        result.status.code(),
        Some(0),
        "{} {}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    Archive::load(&output).unwrap().verify().map(drop).unwrap();
    assert_eq!(fs::read_dir(output.join(".staging")).unwrap().count(), 0);
}

#[test]
fn a_verifier_command_defers_archive_interruption_to_its_owner() {
    let _processes = processes();
    let context = super::command::Context::open().unwrap();
    sys::interrupt(libc::SIGTERM).unwrap();
    let result = super::run::run(
        Command::new("/bin/true"),
        super::run::Stderr::Capture,
        Some(std::time::Duration::from_secs(1)),
    )
    .unwrap();
    assert!(result.status.success());
    assert!(matches!(context.check(), Err(Error::Interrupted(signal)) if signal == libc::SIGTERM));
}

#[test]
fn archive_signal_during_final_record_sync_cleans_up_before_commit() {
    let _processes = processes();
    let mut baseline = Vec::new();
    for failure in [
        None,
        Some(crate::step::Step::Unlink),
        Some(crate::step::Step::Sync),
    ] {
        let nth = failure.map(|point| {
            (
                point,
                baseline.iter().filter(|found| **found == point).count() - 1,
                crate::step::Outcome::Errno(libc::EIO),
            )
        });
        let case = Case::new();
        let dir = checkout(&case, true);
        let output = case.root.join("cancelled-staged-record");
        let observed = output.clone();
        in_checkout(&dir, || {
            let sent = std::rc::Rc::new(std::cell::Cell::new(false));
            let witness = sent.clone();
            crate::step::install(Some(crate::step::Script {
                nth,
                observe: Some(Box::new(move |point| {
                    if point == crate::step::Step::Close
                        && !witness.get()
                        && fs::read_dir(observed.join(".staging")).is_ok_and(|entries| {
                            entries.flatten().any(|entry| {
                                entry
                                    .file_name()
                                    .to_str()
                                    .is_some_and(|name| name.ends_with(".build"))
                            })
                        })
                    {
                        assert!(!observed.join("build").exists());
                        witness.set(true);
                        sys::interrupt(libc::SIGTERM).unwrap();
                    }
                })),
                ..crate::step::Script::default()
            }));
            let result = archive(&cargo(), &output);
            let script = crate::step::install(None).unwrap();
            assert!(sent.get());
            let error = result.unwrap_err();
            if let Some((point, index, _)) = nth {
                assert!(matches!(error, Error::Store(_)), "{error}");
                assert_eq!(error.exit(), Sim::Incomplete);
                assert_eq!(
                    script
                        .reached
                        .iter()
                        .filter(|found| **found == point)
                        .count(),
                    index + 1
                );
            } else {
                assert_eq!(error.exit(), Sim::Interrupted);
                baseline = script.reached;
            }
            assert!(!output.join("build").exists());
            assert_eq!(
                fs::read_dir(output.join(".staging")).unwrap().count(),
                usize::from(failure == Some(crate::step::Step::Unlink))
            );
        });
    }
}

#[test]
fn archive_signal_during_publication_leaves_no_build_or_staged_temporary() {
    let _processes = processes();
    let case = Case::new();
    let dir = checkout(&case, true);
    let output = case.root.join("cancelled-publication");
    let observed = output.clone();
    in_checkout(&dir, || {
        let sent = std::rc::Rc::new(std::cell::Cell::new(false));
        let witness = sent.clone();
        crate::step::install(Some(crate::step::Script {
            observe: Some(Box::new(move |point| {
                if point == crate::step::Step::Check
                    && observed.join(".state").is_file()
                    && !observed.join("build").exists()
                    && !witness.get()
                {
                    witness.set(true);
                    sys::interrupt(libc::SIGTERM).unwrap();
                }
            })),
            ..crate::step::Script::default()
        }));
        let result = archive(&cargo(), &output);
        crate::step::install(None);
        assert!(sent.get());
        assert_eq!(result.unwrap_err().exit(), Sim::Interrupted);
        assert!(!output.join("build").exists());
        assert_eq!(fs::read_dir(output.join(".staging")).unwrap().count(), 0);
    });
}
