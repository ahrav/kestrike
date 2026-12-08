//! These cases start `python3` on `scripts/verify-receipts.py` over synthetic GenMC evidence and read
//! the one JSON report the verifier writes to its standard output. The tools binary's
//! `judge-genmc judge` writes the evidence's report and receipt. [`bounded`] runs each start of the
//! judge, the verifier and a stand-in with [`LIMIT`], reads both streams through pipes and kills the
//! started process group at the deadline.
//! Each verifier start runs [`ENTRY`], which sets the verifier's `GENMC` command prefix from the
//! `genmc` argument of [`verified_in`]; [`verified`] passes [`BINARY`] and the checkout's top.
//! Each verifier start unsets `GITHUB_STEP_SUMMARY`, which keeps the enclosing workflow's step summary
//! unchanged.
#![cfg(target_os = "linux")]

mod ends;
mod imported;
mod rejudged;

use std::ffi::OsString;
use std::fs::{self, DirBuilder};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Duration;

use kestrike_tools::genmc::case::check_line;
use kestrike_tools::genmc::check_names;
use kestrike_tools::genmc::identity::{pin_lines, tree};
use kestrike_tools::json::{self, Object, Value, parse_unique};
use kestrike_tools::python::hexdigest;

use crate::genmc_declaration::{EXPECTED, ROOT, array, has, member, object, string, text};
use crate::restart::{bounded, executable};
use crate::weaken_orderings::standins::{graph_of, positive, violation};

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
/// `LIMIT` bounds one start of the judge, the verifier or a stand-in, counted from its spawn.
const LIMIT: Duration = Duration::from_secs(120);
const REVISION: &str = "0123456789abcdef0123456789abcdef01234567";
const NIGHTLY: &str = "nightly-2026-07-27";
/// `LDD` prints one libLLVM line for the stand-in binary, with the path in `STUB_LDD_LIBLLVM`.
const LDD: &str =
    "#!/bin/sh\nprintf '\\tlibLLVM.so.22.1 => %s (0x00007f00)\\n' \"$STUB_LDD_LIBLLVM\"\n";

/// `profile` lists the cases of the profile `name`: the `pr` cases and those of `name`, sorted and
/// deduplicated. It panics on an invalid declared case name before any caller joins a name to a path.
fn profile(name: &str) -> Vec<String> {
    check_names(&EXPECTED).unwrap_or_else(|error| panic!("{error}"));
    let profiles = member(&EXPECTED, "profiles");
    let mut cases: Vec<String> = ["pr", name]
        .iter()
        .flat_map(|named| array(member(profiles, named)).iter())
        .map(|case| string(case).to_owned())
        .collect();
    cases.sort_unstable();
    cases.dedup();
    cases
}

/// `made` creates `dir` and its missing parents with mode 0700 and keeps an existing directory.
fn made(dir: &Path) {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .unwrap_or_else(|error| panic!("{}: {error}", dir.display()));
}

/// `put` creates the parents of `path` through [`made`] and writes `text` over any existing file.
fn put(path: &Path, text: &str) {
    made(path.parent().expect("a file has a directory"));
    fs::write(path, text).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn read_json(path: &Path) -> Value {
    parse_unique(&read(path)).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn sha256(path: &Path) -> String {
    hexdigest(&fs::read(path).unwrap_or_else(|error| panic!("{}: {error}", path.display())))
}

fn shown(path: &Path) -> &str {
    path.to_str().expect("a scratch path of UTF-8")
}

/// `patch_names` lists the sorted `.patch` names of `verification/genmc/patches`, matched on bytes
/// before decoding.
fn patch_names() -> Vec<String> {
    let directory = ROOT.join("verification/genmc/patches");
    let mut names: Vec<String> = fs::read_dir(&directory)
        .unwrap_or_else(|error| panic!("{}: {error}", directory.display()))
        .map(|entry| entry.expect("the patches list").file_name())
        .filter(|name| name.as_encoded_bytes().ends_with(b".patch"))
        .map(|name| name.into_string().expect("a patch name of UTF-8"))
        .collect();
    names.sort_unstable();
    names
}

/// `with` copies the object `value` and sets `key` to `member`, in place where the key exists.
fn with(value: &Value, key: &str, member: Value) -> Value {
    let mut changed = object(value).clone();
    changed.insert(key, member);
    Value::Object(changed)
}

/// `rustc_text` returns a `sh` script that prints `rustc -vV` output with the declared release,
/// commit and LLVM version.
fn rustc_text() -> String {
    let declared = member(&EXPECTED, "rustc");
    let (release, commit) = (
        string(member(declared, "release")),
        string(member(declared, "commit")),
    );
    let llvm = string(member(declared, "llvm"));
    let lines = format!(
        "rustc {release} ({} 2026-07-26)\nbinary: rustc\ncommit-hash: {commit}\ncommit-date: 2026-07-26\n\
         host: x86_64-unknown-linux-gnu\nrelease: {release}\nLLVM version: {llvm}\n",
        &commit[..9]
    );
    assert!(
        !lines.contains('\''),
        "the declared identity holds no apostrophe"
    );
    format!("#!/bin/sh\nprintf '%s' '{lines}'\n")
}

/// `violation_text` is the violation output of `case` at the line of the `check!` that carries the
/// first of its declared checks.
fn violation_text(case: &Value) -> String {
    let check = &array(member(case, "checks"))[0];
    let line = check_line(&ROOT, case, check).unwrap_or_else(|error| panic!("{error}"));
    let file = Path::new(string(member(case, "file")));
    violation(
        line,
        &file.file_name().expect("a kernel file").to_string_lossy(),
    )
}

/// `Host` is a directory that holds the stand-ins of the GenMC toolchain, its identity record and
/// the evidence directory `genmc` of one lane run.
struct Host {
    dir: PathBuf,
}

impl Host {
    fn new(dir: PathBuf) -> Self {
        made(&dir);
        Self { dir }
    }

    fn evidence(&self) -> PathBuf {
        self.dir.join("genmc")
    }

    fn library(&self) -> PathBuf {
        self.dir.join("genmc-lib/libLLVM.so.22.1")
    }

    fn ldd(&self) -> PathBuf {
        self.dir.join("genmc-bin/ldd")
    }

    fn sysroot(&self) -> PathBuf {
        self.dir.join(format!(
            "rust/toolchains/{NIGHTLY}-x86_64-unknown-linux-gnu"
        ))
    }

    /// `env` is the lane's environment beside the caller's: the `ldd` stand-in's directory first on
    /// `PATH`, and `STUB_LDD_LIBLLVM` set to the library path the `ldd` stand-in reports.
    fn env(&self) -> [(&'static str, OsString); 2] {
        let mut path = self.dir.join("genmc-bin").into_os_string();
        path.push(":");
        path.push(std::env::var_os("PATH").expect("the test process has a PATH"));
        [
            ("PATH", path),
            ("STUB_LDD_LIBLLVM", self.library().into_os_string()),
        ]
    }

    /// `identity` is the toolchain's identity record: the declared versions, the patch and recipe
    /// SHA-256 digests, the `sysroot` path with the `rustc` digest, the binary and libLLVM paths with
    /// their digests, and the `genmc-std` path with its tree.
    fn identity(&self, binary: &Path, std: &Path, sysroot: &Path, rustc: &Path) -> Value {
        let mut compiler = object(member(&EXPECTED, "rustc")).clone();
        compiler.insert("name", text(NIGHTLY));
        compiler.insert("toolchain", text(shown(sysroot)));
        compiler.insert("sha256", text(&sha256(rustc)));
        let directory = ROOT.join("verification/genmc/patches");
        let mut patches = Object::new();
        for name in patch_names() {
            patches.insert(name.as_str(), text(&sha256(&directory.join(&name))));
        }
        let file = |path: &Path| {
            let mut held = Object::new();
            held.insert("path", text(shown(path)));
            held.insert("sha256", text(&sha256(path)));
            Value::Object(held)
        };
        let mut tree_of = Object::new();
        tree_of.insert("path", text(shown(std)));
        tree_of.insert(
            "tree",
            text(&tree(std).unwrap_or_else(|error| panic!("{error}"))),
        );
        let mut record = Object::new();
        record.insert("upstream", member(&EXPECTED, "upstream").clone());
        record.insert("llvm", member(&EXPECTED, "llvm").clone());
        record.insert("clang", text("clang version 22.1.8"));
        record.insert("rustc", Value::Object(compiler));
        record.insert("cxx", text("g++ (GCC) 14.2.1 20250110 (Red Hat 14.2.1-7)"));
        record.insert("patches", Value::Object(patches));
        record.insert(
            "recipe",
            text(&sha256(&ROOT.join("verification/genmc/provision.sh"))),
        );
        record.insert("binary", file(binary));
        record.insert("libllvm", file(&self.library()));
        record.insert("genmc_std", Value::Object(tree_of));
        Value::Object(record)
    }

    /// `judged` writes the evidence of every case of `profile_name` into the directory `genmc` and
    /// runs `judge-genmc judge` on the evidence directory with this host as the toolchain. Repeated
    /// calls overwrite files at matching paths.
    fn judged(&self, profile_name: &str, outputs: &[(&str, String)]) -> PathBuf {
        let evidence = self.evidence();
        let (binary, std) = (self.dir.join("genmc-bin/genmc"), self.dir.join("genmc-std"));
        put(&binary, "genmc\n");
        put(&self.library(), "libLLVM\n");
        put(&std.join("src/lib.rs"), "pub use std::*;\n");
        let sysroot = self.sysroot();
        let rustc = sysroot.join("bin/rustc");
        made(&sysroot.join("bin"));
        executable(&rustc, &rustc_text());
        let identity = self.identity(&binary, &std, &sysroot, &rustc);
        let record = json::line(&identity);
        put(&evidence.join("identity.json"), &record);
        put(&self.dir.join("identity.json"), &record);
        let pins = pin_lines(&identity).unwrap_or_else(|error| panic!("{error}"));
        let pins: Vec<String> = pins.iter().map(ToString::to_string).collect();
        put(
            &evidence.join("pins.txt"),
            &format!("{}\n", pins.join("\n")),
        );
        put(&evidence.join("cargo-config.json"), "{}\n");
        let package = Path::new(string(member(&EXPECTED, "package")));
        let options = array(member(&EXPECTED, "options"));
        for name in profile(profile_name) {
            let declared = member(member(&EXPECTED, "cases"), &name);
            let expects_positive = string(member(declared, "expect")) == "positive";
            let file = |suffix: &str| evidence.join(format!("genmc-{name}.{suffix}"));
            let output = match outputs.iter().find(|(named, _)| *named == name) {
                Some((_, output)) => output.clone(),
                None if expects_positive => positive(3),
                None => violation_text(declared),
            };
            put(&file("txt"), &output);
            put(&file("exit"), if expects_positive { "0\n" } else { "42\n" });
            let mut argv = vec![shown(&binary).to_owned()];
            argv.extend(options.iter().map(|option| string(option).to_owned()));
            argv.push(format!("--dump-error-graph={}", shown(&file("dot"))));
            let run = package
                .with_file_name(format!("run-{name}"))
                .join("Cargo.toml");
            argv.push(shown(&ROOT.join(run)).to_owned());
            put(&file("argv"), &format!("{}\n", argv.join("\n")));
            let env = format!(
                "CASE={name}\nRUSTUP_TOOLCHAIN={NIGHTLY}\nRUSTC={}/bin/rustc\nRUSTC_WRAPPER=\n\
                 RUSTC_WORKSPACE_WRAPPER=\n",
                shown(&sysroot)
            );
            put(&file("env"), &env);
            if has(declared, "intrinsics") {
                let intrinsics = array(member(declared, "intrinsics"));
                let lines: Vec<&str> = intrinsics.iter().map(string).collect();
                put(&file("intrinsics"), &format!("{}\n", lines.join("\n")));
            }
            if !expects_positive {
                put(&file("dot"), &graph_of(&output));
            }
        }
        executable(&self.ldd(), LDD);
        let written = ["report.json", "receipt.json"].map(|name| evidence.join(name));
        for path in &written {
            match fs::remove_file(path) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    panic!("{}: {error}", path.display())
                }
                _ => {}
            }
        }
        let mut command = Command::new(BINARY);
        command
            .arg(ROOT.as_path())
            .args([
                "judge-genmc",
                "judge",
                "--profile",
                profile_name,
                "--toolchain",
            ])
            .arg(&self.dir)
            .arg("--evidence")
            .arg(&evidence)
            .args(["--revision", REVISION])
            .envs(self.env());
        let judged = bounded(command, LIMIT);
        assert!(
            written.iter().all(|path| path.is_file()),
            "the judge exited {:?} with no report or receipt: {}",
            judged.status,
            String::from_utf8_lossy(&judged.stderr)
        );
        evidence
    }

    /// `credit` starts the verifier's `credit` of the GenMC lane's `profile_name` on
    /// `self.evidence()` with `self.evidence().join(receipt)` and [`Host::env`].
    fn credit(&self, profile_name: &str, receipt: &str) -> Verdict {
        self.credit_in(&self.evidence(), profile_name, receipt, false)
    }

    /// `credit_in` is [`Host::credit`] over the evidence directory `evidence`, with `--read-only`
    /// where `read_only` holds.
    fn credit_in(
        &self,
        evidence: &Path,
        profile_name: &str,
        receipt: &str,
        read_only: bool,
    ) -> Verdict {
        let receipt = evidence.join(receipt);
        let mut args = vec![
            "credit",
            "--job",
            "genmc",
            "--module",
            profile_name,
            "--receipt",
            shown(&receipt),
            "--evidence",
            shown(evidence),
            "--revision",
            REVISION,
        ];
        if read_only {
            args.push("--read-only");
        }
        verified(&args, &self.env())
    }
}

/// `Verdict` is one start of the verifier: its exit code, its standard output and that output read as
/// one JSON document.
struct Verdict {
    code: i32,
    text: String,
    report: Value,
}

impl Verdict {
    fn refusals(&self) -> &[Value] {
        array(member(&self.report, "refusals"))
    }

    /// `reasons` lists the reasons of the refusals whose code is `code`, or of every refusal where
    /// `code` is `None`, in the report's order.
    fn reasons(&self, code: Option<&str>) -> Vec<&str> {
        self.refusals()
            .iter()
            .filter(|refusal| code.is_none_or(|code| string(member(refusal, "code")) == code))
            .map(|refusal| string(member(refusal, "reason")))
            .collect()
    }

    fn codes(&self) -> Vec<&str> {
        let codes = self
            .refusals()
            .iter()
            .map(|refusal| member(refusal, "code"));
        codes.map(string).collect()
    }

    fn obligations(&self) -> Vec<&str> {
        array(member(&self.report, "obligations"))
            .iter()
            .map(string)
            .collect()
    }
}

/// `verified` starts `python3` on `scripts/verify-receipts.py` with `args` in the checkout's top,
/// removing the inherited `GITHUB_STEP_SUMMARY` before applying `env`.
fn verified(args: &[&str], env: &[(&str, OsString)]) -> Verdict {
    verified_in(&ROOT, &[BINARY, shown(&ROOT)], args, env)
}

const ENTRY: &str = "import importlib.util, json, sys\n\
    spec = importlib.util.spec_from_file_location('verify_receipts', sys.argv[1])\n\
    verify = importlib.util.module_from_spec(spec)\n\
    sys.modules['verify_receipts'] = verify\n\
    spec.loader.exec_module(verify)\n\
    verify.GENMC = json.loads(sys.argv[2])\n\
    sys.exit(verify.main(sys.argv[3:]))\n";

/// `verified_in` is [`verified`] run in `cwd`, with `genmc` as the words ahead of `bounded-start` in
/// each start of `judge-genmc`.
fn verified_in(cwd: &Path, genmc: &[&str], args: &[&str], env: &[(&str, OsString)]) -> Verdict {
    let words = Value::Array(genmc.iter().map(|word| text(word)).collect());
    let mut command = Command::new("python3");
    command
        .args(["-c", ENTRY])
        .arg(ROOT.join("scripts/verify-receipts.py"))
        .arg(json::line(&words))
        .args(args)
        .current_dir(cwd)
        .env_remove("GITHUB_STEP_SUMMARY")
        .envs(env.iter().map(|(name, value)| (name, value)));
    let out: Output = bounded(command, LIMIT);
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    let code = out
        .status
        .code()
        .unwrap_or_else(|| panic!("the verifier ended by {:?}: {stderr}", out.status));
    let text = String::from_utf8(out.stdout).expect("the report is UTF-8");
    let report = parse_unique(&text)
        .unwrap_or_else(|error| panic!("no JSON report ({error}): {text:?} {stderr}"));
    Verdict { code, text, report }
}

/// `aggregated` starts the verifier's `aggregate` of `lanes` for `event`, run 7 and attempt 1, and
/// returns the `reason` of the entry of `lane` in its report.
fn aggregated(lanes: &Path, event: &str, lane: &str) -> Value {
    let args = [
        "aggregate",
        "--lanes",
        shown(lanes),
        "--event",
        event,
        "--revision",
        REVISION,
        "--run",
        "7",
        "--run-attempt",
        "1",
    ];
    let verdict = verified(&args, &[]);
    let entries = match object(&verdict.report).get("lanes") {
        Some(entries) => array(entries),
        None => panic!("the aggregate lists no lanes: {}", verdict.text),
    };
    let entry = entries
        .iter()
        .find(|entry| string(member(entry, "lane")) == lane)
        .unwrap_or_else(|| panic!("no entry of {lane}: {}", verdict.text));
    member(entry, "reason").clone()
}

/// `download` copies the files of `evidence` into `lanes/evidence-<job>-7-1`, where the aggregation
/// reads a downloaded artifact, with the receipt's `ci` naming run 7, attempt 1 and `job`, and a
/// saved `credit.json` containing `{"refusals": []}`.
fn download(evidence: &Path, lanes: &Path, job: &str) -> PathBuf {
    let path = lanes.join(format!("evidence-{job}-7-1"));
    made(&path);
    for entry in fs::read_dir(evidence).expect("the evidence lists") {
        let entry = entry.expect("the evidence lists");
        assert!(
            entry.file_type().expect("an entry's type").is_file(),
            "{entry:?}"
        );
        fs::copy(entry.path(), path.join(entry.file_name())).expect("the evidence copies");
    }
    let mut ci = Object::new();
    ci.insert("GITHUB_RUN_ID", text("7"));
    ci.insert("GITHUB_RUN_ATTEMPT", text("1"));
    ci.insert("GITHUB_JOB", text(job));
    let receipt = with(
        &read_json(&path.join("receipt.json")),
        "ci",
        Value::Object(ci),
    );
    put(&path.join("receipt.json"), &json::line(&receipt));
    put(&path.join("credit.json"), "{\"refusals\": []}");
    path
}

/// `genmc_records` lists the id and module of each GenMC record of the obligation catalog, in the
/// catalog's order.
fn genmc_records() -> Vec<(String, String)> {
    let catalog = crate::genmc_declaration::parsed("verification/obligations.json");
    array(member(&catalog, "records"))
        .iter()
        .filter(|record| string(member(record, "job")) == "genmc")
        .map(|record| {
            let id = string(member(record, "id")).to_owned();
            (id, string(member(record, "module")).to_owned())
        })
        .collect()
}
