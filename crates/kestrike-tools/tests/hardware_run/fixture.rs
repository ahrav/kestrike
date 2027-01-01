//! Each hardware role run uses a scratch directory with a clean Git checkout the lane runs in,
//! shell stand-ins for Cargo, `rustc` and the test executable, a built `/proc` and `/sys` whose
//! facts the platform row's envelope records, the boot identity, a mappings file and the committed
//! hardware manifest with that row supported.
//!
//! The stand-in test executable lists each case it is asked for once and runs a case by writing
//! `plan.out` to standard output and `plan.err` to standard error and then running the shell text
//! of `plan.then`, which is empty until a case writes one. A copy that fails is the stand-in's
//! exit status, and `plan.then` does not run behind it. [`State::lane`] restarts the
//! Rust test harness in the checkout, where [`lane_role`] calls the library's `run` with the
//! arguments of `args.json` and writes its exit code and both streams to the state.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use kestrike_tools::hardware_host::{Kernel, host_facts};
use kestrike_tools::hardware_lane as hl;
use kestrike_tools::hardware_run::{RoleHost, run};
use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::temp_dir::make_temp_dir;
use kestrike_tools::text::Text;

use crate::restart::{Start, bounded, executable, started_again};
use crate::scratch_support::scratch_root;

const ROLE: &str = "HARDWARE_RUN_LANE_START";
/// The variable by which [`State::lane`] gives the role its state directory.
pub const STATE: &str = "HARDWARE_RUN_LANE_STATE";
const ROLE_TEST: &str = "hardware_run::fixture::lane_role";
const LIMIT: Duration = Duration::from_secs(120);
/// The file of a state whose presence makes [`lane_role`] refuse each unlock of a file's lock.
const UNLOCKS: &str = "unlocks-refused";
pub const ROW: &str = "x86_64-nitro-ebs";
pub const FUNCTION: &str = "0000:00:1e.0";
const BOOT: &str = "0123abcd-0000-4000-8000-00000000beef";

fn kernel() -> Kernel {
    let words = ["Linux", "stand-in", "6.1.0-stand-in", "#1 SMP", "x86_64"];
    Kernel::new(
        words.map(Text::from),
        Text::from("x86_64"),
        4096,
        [65536, 65536],
    )
}

pub fn parsed(text: &str) -> Object {
    match json::parse(text) {
        Ok(Value::Object(object)) => object,
        other => panic!("{text:?} is a JSON object, not {other:?}"),
    }
}

pub fn text(value: &str) -> Value {
    Value::String(Text::from(value))
}

/// `at` panics if `object` lacks `name` or the member has a type other than object.
pub fn at<'o>(object: &'o mut Object, name: &str) -> &'o mut Object {
    match object.get_mut(name) {
        Some(Value::Object(member)) => member,
        other => panic!("{name} is an object, not {other:?}"),
    }
}

pub struct State {
    pub path: PathBuf,
    pub manifest: Object,
    pub revision: String,
    pub environment: Vec<(String, String)>,
    /// Whether [`State::lane`] starts the role's process with SIGTERM blocked. The role's thread
    /// unblocks the signal where the lane records it, and each other thread of the process
    /// inherits the block, so a SIGTERM sent to the process reaches the role's thread alone.
    pub term_blocked: bool,
}

impl Drop for State {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

pub struct Lane {
    pub code: u8,
    pub out: String,
    pub err: String,
}

impl Lane {
    /// `receipt_path` uses the first line in `err` with the prefix `receipt: ` and panics if none
    /// matches.
    pub fn receipt_path(&self) -> PathBuf {
        let named = self
            .err
            .lines()
            .find_map(|line| line.strip_prefix("receipt: "));
        PathBuf::from(named.unwrap_or_else(|| panic!("the run names its receipt: {}", self.err)))
    }

    /// `section` panics if it cannot locate or read the receipt, parse it as a JSON object, or
    /// find an object-valued `hardware` member.
    pub fn section(&self) -> Object {
        let receipt = fs::read_to_string(self.receipt_path()).expect("the receipt reads");
        match parsed(&receipt).get("hardware") {
            Some(Value::Object(section)) => section.clone(),
            other => panic!("the receipt holds its hardware section, not {other:?}"),
        }
    }
}

fn git(tree: &Path, args: &[&str]) -> String {
    let mut command = Command::new("/usr/bin/git");
    crate::git_support::unmaintained(&mut command)
        .args([
            "-c",
            "user.name=lane",
            "-c",
            "user.email=lane@example.invalid",
        ])
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
            "-C",
        ])
        .arg(tree)
        .args(args)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", tree)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .stdin(Stdio::null());
    let output = bounded(command, LIMIT);
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "git {args:?}: {said}");
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

fn tree(root: &Path, files: &[(&str, &str)]) {
    for (path, text) in files {
        let path = root.join(path);
        fs::create_dir_all(path.parent().expect("a file has a parent")).expect("the directory");
        fs::write(&path, text).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    }
}

impl State {
    /// `new` takes the hardware manifest of this checkout and makes [`ROW`] supported on machine
    /// `x86_64` with an envelope that holds the facts `host_facts` reads from the built `/proc` and
    /// `/sys`, the first two CPU features among them, and a text for each field the row alone
    /// records. Each case gets a deadline of 20 s and a grace of 2 s.
    pub fn new() -> Self {
        let made = make_temp_dir("kestrike-tools-hardware-run-", scratch_root());
        let path = made.expect("the state directory is made");
        let root = path.to_str().expect("the scratch path is UTF-8");
        assert!(!root.contains('\''), "{root} holds an apostrophe");
        let device = format!("sys/bus/pci/devices/{FUNCTION}");
        tree(
            &path,
            &[
                (
                    "proc/cpuinfo",
                    "processor\t: 0\nvendor_id\t: GenuineIntel\ncpu family\t: 6\nmodel\t\t: 85\nmodel name\t: Stand-in CPU\nflags\t\t: fpu vme sse2\n",
                ),
                (
                    "proc/meminfo",
                    "MemTotal: 1024 kB\nHugePages_Total: 0\nHugepagesize: 2048 kB\n",
                ),
                ("proc/cmdline", "quiet\n"),
                (
                    "sys/devices/virtual/dmi/id/product_name",
                    "stand-in.large\n",
                ),
                ("sys/devices/virtual/dmi/id/bios_version", "1.0\n"),
                ("sys/devices/virtual/dmi/id/board_asset_tag", "i-stand-in\n"),
                ("sys/devices/system/node/online", "0\n"),
                ("sys/kernel/iommu_groups/0/reserved_regions", ""),
                (&format!("{device}/vendor"), "0x1d0f\n"),
                (&format!("{device}/device"), "0x8061\n"),
                ("boot_id", &format!("{BOOT}\n")),
                (
                    "mappings",
                    &format!("format=4\nnvme.bdf={FUNCTION}\nnvme.kind=ebs\n"),
                ),
                ("pkg/Cargo.toml", ""),
                ("checkout/tracked", "tracked\n"),
                ("plan.out", ""),
                ("plan.err", ""),
                ("plan.then", ""),
            ],
        );
        let listing = "if [ \"$1\" = --list ]; then\n    for last; do :; done\n    echo \"$last: test\"\n    exit 0\nfi\n";
        let stands = format!(
            "#!/bin/sh\n{listing}/usr/bin/cat '{root}/plan.out' &&\n/usr/bin/cat '{root}/plan.err' >&2 &&\n. '{root}/plan.then'\n"
        );
        executable(&path.join("kestrike-stand-in"), &stands);
        let metadata = format!(
            r#"{{"packages":[{{"name":"kestrike","version":"0.1.0","manifest_path":"{root}/pkg/Cargo.toml"}}]}}"#
        );
        let built = format!(
            r#"{{"reason":"compiler-artifact","target":{{"name":"kestrike","kind":["lib"]}},"profile":{{"test":true}},"executable":"{root}/kestrike-stand-in"}}"#
        );
        let cargo = format!(
            "#!/bin/sh\ncase \"$1\" in\n-V) echo 'cargo 1.99.0 (stand-in)' ;;\nmetadata) echo '{metadata}' ;;\n*) echo '{built}' ;;\nesac\n"
        );
        executable(&path.join("cargo"), &cargo);
        fs::create_dir(path.join("bin")).expect("the bin directory is made");
        executable(
            &path.join("bin/rustc"),
            "#!/bin/sh\necho 'rustc 1.99.0 (stand-in)'\n",
        );
        let checkout = path.join("checkout");
        git(&checkout, &["init", "-q"]);
        git(&checkout, &["add", "tracked"]);
        git(&checkout, &["commit", "-q", "-m", "tracked"]);
        let revision = git(&checkout, &["rev-parse", "HEAD"]);
        let committed =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/hardware-profiles.json");
        let mut manifest = parsed(&fs::read_to_string(committed).expect("the manifest reads"));
        let declared = parsed(&format!(
            r#"{{"envelope":{{"devices":{{"{FUNCTION}":null}}}}}}"#
        ));
        let facts = host_facts(
            &path.join("proc"),
            &path.join("sys"),
            &kernel(),
            &Value::Object(declared),
        );
        let facts = facts.expect("the built host's facts read");
        let mut envelope = Object::new();
        for field in hl::ENVELOPE_FIELDS {
            let value = match facts.get(field) {
                Some(Value::Array(features)) if field == "cpu_features" => {
                    Value::Array(features[..2].to_vec())
                }
                Some(value) if hl::OBSERVED.contains(&field) => value.clone(),
                _ => text(&format!("test {field}")),
            };
            envelope.insert(field, value);
        }
        let row = at(at(&mut manifest, "platforms"), ROW);
        row.insert("supported", Value::Bool(true));
        row.insert("machine", text("x86_64"));
        row.insert("envelope", Value::Object(envelope));
        let mut state = Self {
            environment: vec![("KESTRIKE_MAPPINGS".to_owned(), format!("{root}/mappings"))],
            term_blocked: false,
            path,
            manifest,
            revision,
        };
        state.each_case(|case| {
            case.insert("deadline", Value::Integer(20_u64.into()));
            case.insert("grace", Value::Integer(2_u64.into()));
        });
        state
    }

    fn each_case(&mut self, mut change: impl FnMut(&mut Object)) {
        let profiles = at(&mut self.manifest, "profiles");
        let names: Vec<Text> = profiles.iter().map(|(name, _)| name.clone()).collect();
        for name in names {
            let Some(Value::Object(profile)) = profiles.get_mut(&name.to_string()) else {
                panic!("the profile {name} is an object");
            };
            let roles = at(profile, "roles");
            let owners: Vec<Text> = roles.iter().map(|(role, _)| role.clone()).collect();
            for owner in owners {
                let Some(Value::Array(cases)) = at(roles, &owner.to_string()).get_mut("cases")
                else {
                    panic!("the role {owner} holds its cases");
                };
                for case in cases {
                    let Value::Object(case) = case else {
                        panic!("a case is an object");
                    };
                    change(case);
                }
            }
        }
    }

    pub fn at(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }

    /// The observer directory at the place a sweep gives it by default: `observer` under the
    /// artifacts directory that [`State::lane`] names, beside the run directory of each role.
    pub fn observer(&self) -> String {
        let root = self.path.to_str().expect("the scratch path is UTF-8");
        format!("{root}/artifacts/observer")
    }

    pub fn disposition(&mut self, profile: &str, disposition: &str) {
        let profile = at(at(&mut self.manifest, "profiles"), profile);
        at(profile, "platforms").insert(ROW, text(disposition));
    }

    /// `plan` sets what the stand-in test executable prints when it runs `case`: the passing
    /// libtest lines on standard output and one `observe: ` line for each of `observe` on standard
    /// error.
    pub fn plan(&self, case: &str, observe: &[&str]) {
        let passed = format!(
            "test {case} ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 9 \
             filtered out; finished in 0.00s\n"
        );
        fs::write(self.at("plan.out"), passed).expect("the plan's output is written");
        let lines: String = observe
            .iter()
            .map(|line| format!("observe: {line}\n"))
            .collect();
        fs::write(self.at("plan.err"), lines).expect("the plan's errors are written");
    }

    /// `refuse_unlocks` makes each role that [`State::lane`] starts from here on run with every
    /// unlock of a file's lock failing, as [`unlocks_refused`] states.
    pub fn refuse_unlocks(&self) {
        fs::write(self.at(UNLOCKS), "").expect("the setting is written");
    }

    /// `manifest_path` writes the state's manifest and a `rows.json` entry for each distinct
    /// string-valued case `id`, and returns the manifest's path.
    pub fn manifest_path(&mut self) -> PathBuf {
        let mut rows = Object::new();
        self.each_case(|case| {
            if let Some(Value::String(id)) = case.get("id") {
                rows.insert(id.clone(), Value::Object(parsed(r#"{"cause":"hardware"}"#)));
            }
        });
        fs::write(self.at("rows.json"), json::text(&Value::Object(rows))).expect("the rows");
        let path = self.at("manifest.json");
        let written = json::text(&Value::Object(self.manifest.clone()));
        fs::write(&path, written).expect("the manifest is written");
        path
    }

    /// `lane` runs the role `owner` of `profile` in the checkout with `more` behind the fixture's
    /// own arguments. `lane` clears the inherited environment, prepends the fixture's `bin` to
    /// `/usr/bin:/bin`, sets `HOME` and `STATE` to `self.path`, disables system and global Git
    /// configuration, and applies `self.environment` last. With `self.term_blocked` it starts the
    /// role through `env --block-signal=TERM`.
    pub fn lane(&mut self, profile: &str, more: &[&str]) -> Lane {
        let manifest = self.manifest_path();
        let root = self
            .path
            .to_str()
            .expect("the scratch path is UTF-8")
            .to_owned();
        let mut arguments = vec![
            "--profile".to_owned(),
            profile.to_owned(),
            "--role".to_owned(),
            "owner".to_owned(),
            "--platform".to_owned(),
            ROW.to_owned(),
            "--episode".to_owned(),
            "e7".to_owned(),
            "--manifest".to_owned(),
            manifest
                .to_str()
                .expect("the manifest's path is UTF-8")
                .to_owned(),
            "--cargo".to_owned(),
            format!("{root}/cargo"),
            "--artifacts".to_owned(),
            format!("{root}/artifacts"),
            "--custody".to_owned(),
            format!("{root}/custody"),
        ];
        arguments.extend(more.iter().map(|word| (*word).to_owned()));
        let words = Value::Array(arguments.iter().map(|word| text(word)).collect());
        fs::write(self.at("args.json"), json::text(&words)).expect("the arguments are written");
        for name in ["code", "out", "err"] {
            let _ = fs::remove_file(self.at(name));
        }
        let executable = std::env::current_exe().expect("the test executable");
        let mut command = match self.term_blocked {
            true => {
                let mut command = Command::new("/usr/bin/env");
                command.arg("--block-signal=TERM").arg(executable);
                command
            }
            false => Command::new(executable),
        };
        command
            .args(["--exact", ROLE_TEST, "--test-threads", "1"])
            .current_dir(self.at("checkout"))
            .env_clear()
            .env("PATH", format!("{root}/bin:/usr/bin:/bin"))
            .env("HOME", &self.path)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env(STATE, &self.path)
            .envs(self.environment.iter().map(|(name, value)| (name, value)))
            .stdin(Stdio::null());
        let start = Start::of(&mut command, ROLE);
        let output = bounded(command, LIMIT);
        let shown = format!(
            "{}\n{}{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            output.status.success() && start.taken(),
            "the lane's role ran: {shown}"
        );
        let read = |name: &str| {
            fs::read_to_string(self.at(name))
                .unwrap_or_else(|error| panic!("{name}: {error}\n{shown}"))
        };
        Lane {
            code: read("code").trim().parse().expect("the code is a number"),
            out: read("out"),
            err: read("err"),
        }
    }

    /// `judge` judges `receipts` for `profile` against the state's manifest and the checkout's
    /// revision, and returns the exit code and the line the judge writes.
    pub fn judge(&mut self, profile: &str, receipts: &[&Path]) -> (u8, String) {
        let manifest = self.manifest_path();
        let mut args: Vec<OsString> = vec!["--profile".into(), profile.into(), "--manifest".into()];
        args.push(manifest.into_os_string());
        args.extend(["--revision".into(), self.revision.clone().into()]);
        args.extend(
            receipts
                .iter()
                .map(|receipt| receipt.as_os_str().to_owned()),
        );
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = hl::judge(
            &self.path,
            &args,
            |_| Ok::<(), String>(()),
            || Err::<String, String>("the judge is given its revision".to_owned()),
            &mut out,
            &mut err,
        );
        let code = code.expect("the judge writes to memory");
        assert_eq!(
            String::from_utf8_lossy(&err),
            "",
            "the judge reads its arguments"
        );
        (
            code,
            String::from_utf8(out).expect("the judge's line is UTF-8"),
        )
    }
}

/// `unlocks_refused` makes each `flock` of this thread and of its children that unlocks fail
/// with `ENOLCK`, and leaves each `flock` that locks to the kernel: [`fs::File::unlock`] is
/// that call with `LOCK_UN` as its operation, the call's second argument. A lock whose unlock
/// failed ends with the last close of its open file description, which a copy of the
/// descriptor, as a child holds one, keeps open. The function then takes a lock on a file of its
/// own under `state` and panics where the unlock of it does not fail so: a filter that
/// refuses nothing would leave a role under it showing nothing of a failed unlock.
fn unlocks_refused(state: &Path) {
    let unlock = u32::try_from(libc::LOCK_UN).expect("the operation is positive");
    let operation = Some((1, (u32::MAX, unlock)));
    crate::bounded_start::support::refused_at(libc::SYS_flock, operation, libc::ENOLCK);
    let probe = fs::File::create(state.join("unlock-probe")).expect("the probe is made");
    probe.try_lock().expect("the probe's lock is free");
    let refused = probe.unlock().expect_err("the filter refuses the unlock");
    assert_eq!(refused.raw_os_error(), Some(libc::ENOLCK), "{refused}");
}

/// `lane_role` runs the role only in the child that claims the start token from [`State::lane`].
#[test]
fn lane_role() {
    if started_again(ROLE).is_none() {
        return;
    }
    let state = PathBuf::from(std::env::var_os(STATE).expect("the role is given its state"));
    let read = |name: &str| {
        fs::read_to_string(state.join(name)).unwrap_or_else(|error| panic!("{name}: {error}"))
    };
    let Ok(Value::Array(words)) = json::parse(&read("args.json")) else {
        panic!("the arguments are a list");
    };
    let arguments: Vec<OsString> = words
        .iter()
        .map(|word| match word {
            Value::String(word) => OsString::from(word.to_string()),
            other => panic!("an argument is a text, not {other:?}"),
        })
        .collect();
    let rows = parsed(&read("rows.json"));
    if state.join(UNLOCKS).exists() {
        unlocks_refused(&state);
    }
    let kernel = kernel();
    let host = RoleHost {
        proc_root: &state.join("proc"),
        sys_root: &state.join("sys"),
        kernel: &kernel,
        boot: &state.join("boot_id"),
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run(
        &state,
        &arguments,
        &host,
        |_| match fs::read_to_string(state.join("refusal")) {
            Ok(refusal) => Err(refusal),
            Err(_) => Ok::<Object, String>(rows),
        },
        &mut out,
        &mut err,
    );
    let code = code.expect("the role writes to memory");
    fs::write(state.join("out"), out).expect("the output is written");
    fs::write(state.join("err"), err).expect("the errors are written");
    fs::write(state.join("code"), code.to_string()).expect("the code is written");
}
