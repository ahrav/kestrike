use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use super::{committed, derive, judge, judge_sources};
use crate::genmc::refusal::lookup;
use crate::json::{self, Object, Value};
use crate::kani::RUN_RECORD;
use crate::kani::built::{LISTED, batch_record};
use crate::kani::declaration::{Declaration, batch_files, batches, declaration};
use crate::kani::evidence::Evidence;
use crate::kani::identity::{Host, identity, sha256};
use crate::kani::surface::compiled_sources;
use crate::paths::tests::Scratch;
use crate::text::Text;

pub(crate) const REVISION: &str = "0000000000000000000000000000000000000000";

/// A file the `crates/spdk-sys` build script includes from outside the judge's packages: first
/// as Cargo's record spells it below the top, then as Git tracks it.
pub(crate) const TAKEN: [&str; 2] = [
    "crates/spdk-sys/../kestrike-tools/src/measure/sha256.rs",
    "crates/kestrike-tools/src/measure/sha256.rs",
];

/// `recorded` returns a dependency record that names each of `files` below `top` and one
/// absolute path outside it.
pub(crate) fn recorded(top: &Path, files: &[&str]) -> String {
    let spelled = |path: String| path.replace(' ', "\\ ");
    let mut rule = "/target/kani/host/debug/libkestrike.rlib:".to_owned();
    for file in files {
        rule.push(' ');
        rule.push_str(&spelled(top.join(file).display().to_string()));
    }
    rule.push_str(" /target/kani/host/debug/build/spdk-sys/out/generated.rs\n");
    rule
}

pub(crate) fn built(top: &Path) -> String {
    recorded(top, &["crates/kestrike/src/lib.rs", TAKEN[0]])
}

pub(crate) fn checkout() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout resolves")
}

/// A Kani home with a bundle of the declared release, a `cargo-kani` stand-in that prints the
/// identified version, and a path for the evidence directory, all under one scratch directory.
pub(crate) struct Fixture {
    pub(crate) scratch: Scratch,
    pub(crate) home: PathBuf,
    pub(crate) cargo_kani: PathBuf,
    pub(crate) evidence: PathBuf,
}

impl Fixture {
    pub(crate) fn new() -> Self {
        let scratch = Scratch::new("kani-judge");
        let base = scratch.0.clone();
        let home = base.join("home");
        let bundle = home.join("kani-0.68.0");
        fs::create_dir_all(bundle.join("bin")).expect("the bundle is made");
        for name in ["kani-compiler", "kani-driver", "cbmc"] {
            fs::write(bundle.join("bin").join(name), format!("{name}\n"))
                .expect("a program is written");
        }
        let named = "nightly-2026-08-21-aarch64-unknown-linux-gnu";
        fs::write(bundle.join("rust-toolchain-version"), named).expect("the toolchain is named");
        let toolchain = base.join("rustup/toolchains").join(named);
        fs::create_dir_all(toolchain.join("lib")).expect("the toolchain is made");
        fs::write(toolchain.join("lib/librustc_driver.so"), "driver\n")
            .expect("the driver is written");
        symlink(&toolchain, bundle.join("toolchain")).expect("the link is made");
        let cargo_kani = base.join("cargo-kani");
        crate::fixtures::tests::script(
            &cargo_kani,
            "#!/bin/sh\necho 'Kani Rust Verifier 0.68.0 (cargo plugin)'\necho 'CBMC 6.11.0'\n",
        );
        let evidence = base.join("evidence");
        Self {
            scratch,
            home,
            cargo_kani,
            evidence,
        }
    }

    pub(crate) fn host(&self) -> Host<'_> {
        Host::Lane {
            kani_home: &self.home,
            cargo_kani: &self.cargo_kani,
        }
    }

    pub(crate) fn identify(&self) {
        identity(&checkout(), &self.home, &self.cargo_kani, &self.evidence)
            .expect("the identity is taken");
    }

    /// `write_runs` writes the evidence of a complete run of `profile` as the lane writes it, with
    /// `text` giving each batch's output from its harness names, and the run record.
    pub(crate) fn write_runs(&self, profile: &str, text: impl Fn(&[String]) -> String) {
        let expected = declaration(&checkout()).expect("the declaration loads");
        fs::write(self.evidence.join("cargo-config.json"), "{}")
            .expect("the configuration is written");
        fs::write(
            self.evidence.join("Cargo.lock"),
            "[[package]]\nname = \"kestrike\"\nversion = \"0.1.0\"\n",
        )
        .expect("the lock is written");
        fs::write(
            self.evidence.join("kani-list.json"),
            json::line(&listed_by_source(&expected)),
        )
        .expect("the listing is written");
        let built = built(&checkout());
        fs::write(self.evidence.join(LISTED), &built).expect("the record is written");
        let planned = batches(&expected, Some(profile)).expect("the profile cuts");
        for (batch, files) in planned.iter().zip(batch_files(planned.len())) {
            fs::write(self.evidence.join(batch_record(files.stem())), &built)
                .expect("the batch's record is written");
            fs::write(
                self.evidence.join(&files.argv),
                format!("{}\n", command(&expected.cbmc, batch).join("\n")),
            )
            .expect("the argv is written");
            fs::write(self.evidence.join(&files.txt), text(batch)).expect("the output is written");
            fs::write(self.evidence.join(&files.exit), "0\n").expect("the exit is written");
        }
        self.write_record(profile);
    }

    /// `write_record` writes the run record in the lane's form for each planned batch whose argv
    /// file reads as UTF-8. It marks each recorded batch clean at [`REVISION`] and sets `complete`
    /// where the record holds every batch planned for `profile`.
    pub(crate) fn write_record(&self, profile: &str) {
        let expected = declaration(&checkout()).expect("the declaration loads");
        let count = batches(&expected, Some(profile))
            .expect("the profile cuts")
            .len();
        let lock = sha256(&self.evidence.join("Cargo.lock")).expect("the lock hashes");
        let mut runs = Vec::new();
        for (at, files) in batch_files(count).iter().enumerate() {
            let argv = self.evidence.join(&files.argv);
            let Ok(text) = fs::read_to_string(&argv) else {
                continue;
            };
            let lines: Vec<&str> = text.lines().collect();
            let harnesses: Vec<Value> = lines
                .windows(2)
                .filter(|pair| pair[0] == "--harness")
                .map(|pair| string(pair[1]))
                .collect();
            let mut digests = Object::new();
            for (kind, name) in ["argv", "txt", "exit"].iter().zip(files.names()) {
                digests.insert(
                    *kind,
                    string(&sha256(&self.evidence.join(name)).expect("a batch file hashes")),
                );
            }
            let number = at as u64 + 1;
            let mut entry = Object::new();
            entry.insert("index", Value::Integer(number.into()));
            entry.insert("harnesses", Value::Array(harnesses));
            entry.insert("digests", Value::Object(digests));
            entry.insert("revision", string(REVISION));
            entry.insert("clean", Value::Bool(true));
            entry.insert("lock", string(&lock));
            entry.insert("start", Value::Float(10.0 * number as f64));
            entry.insert("end", Value::Float(10.0 * number as f64 + 5.0));
            runs.push(Value::Object(entry));
        }
        let complete = runs.len() == count;
        let mut run = Object::new();
        for (key, value) in [
            ("invocation", string(&"a".repeat(32))),
            ("profile", string(profile)),
            ("revision", string(REVISION)),
            ("clean", Value::Bool(true)),
            ("lock", string(&lock)),
            ("workers", Value::Integer(2u64.into())),
            ("cap", Value::Null),
            ("total", Value::Integer(1800u64.into())),
            ("started", Value::Float(1.0)),
            ("clock", Value::Float(1.0)),
            ("count", Value::Integer((count as u64).into())),
            ("runs", Value::Array(runs)),
            ("timeout", Value::Null),
            ("complete", Value::Bool(complete)),
        ] {
            run.insert(key, value);
        }
        fs::write(
            self.evidence.join(RUN_RECORD),
            json::line(&Value::Object(run)),
        )
        .expect("the record is written");
    }
}

pub(crate) fn listed_by_source(expected: &Declaration) -> Value {
    let modules: Vec<(String, &Text)> = expected
        .sources
        .iter()
        .map(|source| {
            let path = source.to_str().expect("a declared source is UTF-8");
            let module = path
                .strip_prefix("crates/kestrike/src/")
                .and_then(|below| below.strip_suffix(".rs"))
                .expect("a declared source is a Rust file of the package");
            (format!("{}::", module.replace('/', "::")), source)
        })
        .collect();
    let mut files: BTreeMap<&Text, Vec<Value>> = BTreeMap::new();
    for name in expected.harnesses.keys() {
        let (_, source) = modules
            .iter()
            .filter(|(module, _)| name.starts_with(module.as_str()))
            .max_by_key(|(module, _)| module.len())
            .unwrap_or_else(|| panic!("no declared source holds {name}"));
        files.entry(source).or_default().push(string(name));
    }
    let mut listed = Object::new();
    for (source, names) in files {
        listed.insert(source.clone(), Value::Array(names));
    }
    let mut listing = Object::new();
    listing.insert("standard-harnesses", Value::Object(listed));
    Value::Object(listing)
}

pub(crate) fn string(text: &str) -> Value {
    Value::String(Text::from(text))
}

pub(crate) fn command(cbmc: &[String], names: &[String]) -> Vec<String> {
    let mut argv: Vec<String> = ["cargo", "kani", "-p", "kestrike", "--lib", "--exact"]
        .map(str::to_owned)
        .to_vec();
    for name in names {
        argv.extend(["--harness".to_owned(), name.clone()]);
    }
    argv.extend(
        [
            "-j",
            "2",
            "--output-format",
            "terse",
            "--target-dir",
            "/target",
            "-Z",
            "unstable-options",
            "--cbmc-args",
        ]
        .map(str::to_owned),
    );
    argv.extend(cbmc.iter().cloned());
    argv
}

/// `verified` returns stand-in terse `-j 2` output that reports each harness of `names` with its
/// declared cover and unreachable counts, one check of `failing` failed where `failing` names one.
pub(crate) fn verified(names: &[String], failing: Option<&str>) -> String {
    let expected = declaration(&checkout()).expect("the declaration loads");
    let mut lines = vec![
        "Kani Rust Verifier 0.68.0 (cargo plugin)".to_owned(),
        "CBMC 6.11.0".to_owned(),
        "    Finished `dev` profile target(s) in 1.0s".to_owned(),
    ];
    for (at, name) in names.iter().enumerate() {
        let declared = &expected.harnesses[name];
        let unreachable: u64 = declared
            .unreachable
            .to_string()
            .parse()
            .expect("a small pin");
        let (Some(checks), failed) = (&declared.checks, u8::from(failing == Some(name.as_str())))
        else {
            panic!("{name} has no count of checks");
        };
        lines.push(format!("Thread {}: Checking harness {name}...", at % 2));
        lines.push(format!("Thread {}: ", at % 2));
        lines.push("VERIFICATION RESULT:".to_owned());
        let suffix = if unreachable > 0 {
            format!(" ({unreachable} unreachable)")
        } else {
            String::new()
        };
        lines.push(format!(" ** {failed} of {checks} failed{suffix}"));
        lines.push(format!(
            " ** {0} of {0} cover properties satisfied",
            declared.covers
        ));
        lines.push(
            if failed == 1 {
                "VERIFICATION:- FAILED"
            } else {
                "VERIFICATION:- SUCCESSFUL"
            }
            .to_owned(),
        );
        lines.push("Verification Time: 1.25s".to_owned());
    }
    lines.push("Manual Harness Summary:".to_owned());
    lines.push(format!(
        "Complete - {0} successfully verified harnesses, 0 failures, {0} total.",
        names.len()
    ));
    lines.push(String::new());
    lines.join("\n")
}

#[test]
fn a_complete_run_credits_the_profile_and_its_receipt_binds_each_hashed_source_of_the_judge() {
    let fixture = Fixture::new();
    fixture.identify();
    fixture.write_runs("pr", |names| verified(names, None));
    let top = checkout();
    let (report, receipt) = derive(
        &top,
        &fixture.evidence,
        Some(REVISION),
        Some("pr"),
        &fixture.host(),
    )
    .expect("the judgment derives");
    assert_eq!(
        lookup(&report, "code").expect("an object"),
        Some(&Value::Integer(0u64.into())),
        "{}",
        json::line(&report)
    );
    let Some(Value::Object(inputs)) = lookup(&receipt, "inputs").expect("an object") else {
        panic!("the receipt binds its inputs");
    };
    let sources: Vec<String> = crate::judges::files("kani")
        .expect("kani is a judge of the build")
        .iter()
        .map(|path| format!("crates/kestrike-tools/{path}"))
        .collect();
    assert!(!sources.is_empty());
    assert_eq!(judge_sources(), sources);
    for source in &sources {
        let digest = sha256(&top.join(source)).expect("the source hashes");
        assert_eq!(inputs.get(source), Some(&string(&digest)), "{source}");
    }
    let expected = declaration(&top).expect("the declaration loads");
    let planned = batches(&expected, Some("pr")).expect("the profile cuts");
    for files in batch_files(planned.len()) {
        for name in files.names() {
            let digest = sha256(&fixture.evidence.join(name)).expect("the batch file hashes");
            assert_eq!(inputs.get(name), Some(&string(&digest)), "{name}");
        }
    }
    for record in std::iter::once(LISTED.to_owned()).chain(
        batch_files(planned.len())
            .iter()
            .map(|files| batch_record(files.stem())),
    ) {
        let digest = sha256(&fixture.evidence.join(&record)).expect("the record hashes");
        assert_eq!(
            inputs.get(record.as_str()),
            Some(&string(&digest)),
            "{record}"
        );
    }
    let files =
        committed(&top, &Evidence::new(&fixture.evidence)).expect("the committed files list");
    let listing = |extra: &[&str]| -> Vec<PathBuf> {
        compiled_sources(&top, &std::env::vars_os().collect(), extra)
            .expect("the compiled sources list")
            .into_iter()
            .map(|path| top.join(path))
            .collect()
    };
    let reached = local_packages(&top);
    assert_eq!(reached[0], "crates/kestrike");
    let further: Vec<&str> = reached[2..]
        .iter()
        .map(String::as_str)
        .chain([TAKEN[1]])
        .collect();
    let mut compiled: Vec<PathBuf> = std::iter::once(top.join("Cargo.toml"))
        .chain(
            reached
                .iter()
                .map(|package| top.join(package).join("Cargo.toml")),
        )
        .collect();
    compiled.extend_from_slice(&listing(&further)[3..]);
    let included = top.join(TAKEN[1]);
    assert!(included.is_file(), "{}", included.display());
    assert_eq!(files.iter().filter(|file| **file == included).count(), 1);
    assert!(!listing(&[]).contains(&included));
    let digest = sha256(&included).expect("the taken file hashes");
    assert_eq!(inputs.get(TAKEN[1]), Some(&string(&digest)));
    let tail: Vec<String> = files[files.len() - sources.len()..]
        .iter()
        .map(|path| {
            path.strip_prefix(&top)
                .expect("under the top")
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(tail, sources);
    assert_eq!(files[3..3 + compiled.len()], compiled[..]);
    assert_eq!(files.len(), 3 + compiled.len() + sources.len());
    // The receipt holds each committed file under the digest of the checkout's own file, and
    // so every tracked file of each local package the build compiles: a receipt that bound
    // the judge's sources and the run's files alone, or those and the files of the cache
    // crate alone, or the manifest and the library source of each package alone, would pass
    // every line above.
    for file in &files {
        let bound = file.strip_prefix(&top).expect("under the top");
        let bound = bound.to_str().expect("a UTF-8 path");
        let digest = sha256(file).expect("the file hashes");
        assert_eq!(inputs.get(bound), Some(&string(&digest)), "{bound}");
    }
    // The loop above takes its files from the judge's own list. The files that the receipt
    // owes come from outside the judge: Git's list, by a call of the case's own, of each
    // package that the case's own walk of the manifests reaches. A judge whose listing left
    // a tracked file of such a package out would pass the loop above and fails here.
    for package in &reached {
        let tracked = tracked(&top, package);
        assert!(!tracked.is_empty(), "{package}");
        for name in &tracked {
            let digest = sha256(&top.join(name)).expect("the file hashes");
            assert_eq!(inputs.get(name), Some(&string(&digest)), "{name}");
        }
    }
}

/// `tracked` is each file of `package` that Git tracks in the checkout at `top`, by its path
/// below the top: one `git ls-files` of the cases' own, apart from the judge's listing, with
/// no repository named in its environment.
fn tracked(top: &Path, package: &str) -> Vec<String> {
    let mut git = std::process::Command::new("git");
    git.arg("-C").arg(top);
    git.args(["ls-files", "-z", "--", package]);
    for name in crate::git::REPOSITORY_VARIABLES {
        git.env_remove(name);
    }
    let listed = git.output().expect("git starts");
    let said = String::from_utf8_lossy(&listed.stderr);
    assert!(listed.status.success(), "{package}: {said}");
    let names = String::from_utf8(listed.stdout).expect("paths of UTF-8");
    let names = names.split('\0').filter(|name| !name.is_empty());
    names.map(str::to_owned).collect()
}

fn local_packages(top: &Path) -> Vec<String> {
    let mut reached = vec!["crates/kestrike".to_owned()];
    let mut next = 0;
    while let Some(package) = reached.get(next).cloned() {
        next += 1;
        let manifest = fs::read_to_string(top.join(&package).join("Cargo.toml"))
            .unwrap_or_else(|error| panic!("{package}: {error}"));
        let mut built = false;
        for line in manifest.lines() {
            if line.starts_with('[') {
                built = line.ends_with("dependencies]") && !line.contains("dev-dependencies");
            } else if built && let Some((_, path)) = line.split_once("path = \"../") {
                let name = path.split('"').next().expect("a path closes");
                let local = format!("crates/{name}");
                if !reached.contains(&local) {
                    reached.push(local);
                }
            }
        }
    }
    reached[1..].sort_by_key(|package| (package != "crates/spdk-sys", package.clone()));
    reached
}

#[test]
fn the_committed_list_names_each_local_package_that_a_path_dependency_reaches() {
    let top = checkout();
    let reached = local_packages(&top);
    assert!(
        reached.contains(&"crates/kept-threads".to_owned()),
        "the premise: the package names crates/kept-threads by a path, {reached:?}"
    );
    let absent = Fixture::new();
    let files = committed(&top, &Evidence::new(&absent.evidence)).expect("the files list");
    for package in reached {
        for name in ["Cargo.toml", "src/lib.rs"] {
            let file = top.join(&package).join(name);
            assert!(file.is_file(), "{}", file.display());
            assert!(files.contains(&file), "{}", file.display());
        }
    }
}

fn relisted(evidence: &Path, change: impl FnOnce(&mut Object)) {
    let path = evidence.join("kani-list.json");
    let text = fs::read_to_string(&path).expect("the listing reads");
    let Ok(Value::Object(mut listing)) = json::parse(&text) else {
        panic!("the listing is an object");
    };
    let Some(Value::Object(mut files)) = listing.get("standard-harnesses").cloned() else {
        panic!("the listing maps files");
    };
    change(&mut files);
    listing.insert("standard-harnesses", Value::Object(files));
    fs::write(&path, json::line(&Value::Object(listing))).expect("the listing is written");
}

const ROOT: &str = "crates/kestrike/src/lib.rs";
const PROOF: &str = concat!("kani", "::", "proof");

fn derived(change: impl FnOnce(&mut Object)) -> (Value, Value) {
    let top = checkout();
    let fixture = Fixture::new();
    fixture.identify();
    fixture.write_runs("pr", |names| verified(names, None));
    let judged = || {
        let (report, _) = derive(
            &top,
            &fixture.evidence,
            Some(REVISION),
            Some("pr"),
            &fixture.host(),
        )
        .expect("the judgment derives");
        let member = |key: &str| lookup(&report, key).expect("an object").cloned();
        (
            member("code").expect("a code"),
            member("reason").unwrap_or(Value::Null),
        )
    };
    assert_eq!(
        judged(),
        (Value::Integer(0u64.into()), Value::Null),
        "the control credits"
    );
    relisted(&fixture.evidence, change);
    judged()
}

#[test]
fn a_listing_with_no_key_for_a_declared_source_that_spells_a_proof_refuses_by_the_source() {
    let (code, reason) = derived(|files| {
        let names: Vec<Value> = files
            .iter()
            .flat_map(|(_, names)| match names {
                Value::Array(names) => names.clone(),
                other => panic!("a list of names, not {other:?}"),
            })
            .collect();
        *files = Object::new();
        files.insert(ROOT, Value::Array(names));
    });
    assert_eq!(code, Value::Integer(2u64.into()));
    assert_eq!(
        reason,
        string(&format!(
            "the declared source crates/kestrike/src/failover/arbiter_kani.rs spells {PROOF} and \
             kani-list.json lists no harness in it: the Kani build compiles no harness of that \
             source"
        ))
    );
}

#[test]
fn a_listing_with_a_key_that_is_no_declared_source_refuses_by_the_key() {
    let (code, reason) = derived(|files| {
        let source = "crates/kestrike/src/failover/loss_kani.rs";
        let Some(Value::Array(mut names)) = files.get(source).cloned() else {
            panic!("the listing keys {source}");
        };
        assert!(names.len() > 1, "the source keeps a harness");
        let moved = names.pop().expect("a name");
        files.insert(source, Value::Array(names));
        files.insert(ROOT, Value::Array(vec![moved]));
    });
    assert_eq!(code, Value::Integer(2u64.into()));
    assert_eq!(
        reason,
        string(&format!(
            "kani-list.json lists a harness in 'crates/kestrike/src/lib.rs', which is no \
             declared source that spells {PROOF}: the source rule read no harness there"
        ))
    );
}

type Plant = (&'static str, fn(&Path), &'static str);

/// The test isolates each fault in otherwise creditable evidence. The judge refuses the profile
/// with the fault's rule-specific reason and code 2. The receipt records zero executions.
#[test]
fn each_planted_fault_of_the_bound_files_the_listing_or_the_record_refuses_by_its_own_rule() {
    let top = checkout();
    let plants: [Plant; 11] = [
        (
            "listing record absent",
            |evidence| fs::remove_file(evidence.join("kani-list.d")).expect("removed"),
            "the evidence holds no kani-list.d, Cargo's record of the inputs to the listing's \
             build",
        ),
        (
            "listing record names a path Git does not track",
            |evidence| {
                let read = [ROOT, "crates/kestrike/src/a_file_git_does_not_track.rs"];
                fs::write(evidence.join("kani-list.d"), recorded(&checkout(), &read))
                    .expect("written");
            },
            "the build read 'crates/kestrike/src/a_file_git_does_not_track.rs' below the \
             checkout, and Git tracks no file at or below it, so no receipt can bind that input",
        ),
        (
            "pins absent",
            |evidence| fs::remove_file(evidence.join("pins.txt")).expect("removed"),
            "the evidence holds no regular file pins.txt, which a credited receipt binds",
        ),
        (
            "lock a directory",
            |evidence| {
                fs::remove_file(evidence.join("Cargo.lock")).expect("removed");
                fs::create_dir(evidence.join("Cargo.lock")).expect("made");
            },
            "the evidence holds no regular file Cargo.lock, which a credited receipt binds",
        ),
        (
            "pins not UTF-8",
            |evidence| fs::write(evidence.join("pins.txt"), b"\xff\n").expect("written"),
            "pins.txt is not UTF-8: 'utf-8' codec can't decode byte 0xff in position 0: invalid \
             start byte",
        ),
        (
            "pins other",
            |evidence| fs::write(evidence.join("pins.txt"), "- other\n").expect("written"),
            "pins.txt is not the provenance identity.json records",
        ),
        (
            "pins of 4097 lines",
            |evidence| {
                fs::write(evidence.join("pins.txt"), "- pin\n".repeat(4097)).expect("written");
            },
            "pins.txt holds more than 4096 lines",
        ),
        (
            "pins of 1048577 bytes",
            |evidence| {
                let line = "\u{1}".repeat((1 << 20) + 1);
                fs::write(evidence.join("pins.txt"), line).expect("written");
            },
            "pins.txt holds more than 1048576 bytes",
        ),
        (
            "listing a link",
            |evidence| {
                fs::rename(evidence.join("kani-list.json"), evidence.join("list.json"))
                    .expect("moved");
                symlink("list.json", evidence.join("kani-list.json")).expect("linked");
            },
            "kani-list.json is a symbolic link in the evidence directory",
        ),
        (
            "configuration a link to a shaping one",
            |evidence| {
                let shaping = r#"{"build": {"rustflags": ["-g"]}}"#;
                fs::write(evidence.join("held.json"), shaping).expect("written");
                fs::remove_file(evidence.join("cargo-config.json")).expect("removed");
                symlink("held.json", evidence.join("cargo-config.json")).expect("linked");
            },
            "cargo-config.json is a symbolic link in the evidence directory",
        ),
        (
            "record incomplete",
            |evidence| {
                let path = evidence.join(RUN_RECORD);
                let text = fs::read_to_string(&path).expect("the record reads");
                let changed = text.replace("\"complete\": true", "\"complete\": false");
                assert_ne!(changed, text, "the record names complete");
                fs::write(&path, changed).expect("written");
            },
            "the pr run record is not marked complete: the lane stopped before its last batch \
             exited",
        ),
    ];
    for (name, plant, reason) in plants {
        let fixture = Fixture::new();
        fixture.identify();
        fixture.write_runs("pr", |names| verified(names, None));
        let (report, _) = derive(
            &top,
            &fixture.evidence,
            Some(REVISION),
            Some("pr"),
            &fixture.host(),
        )
        .expect("the judgment derives");
        assert_eq!(
            lookup(&report, "code").expect("an object"),
            Some(&Value::Integer(0u64.into())),
            "{name}: the control credits"
        );
        plant(&fixture.evidence);
        let (report, receipt) = derive(
            &top,
            &fixture.evidence,
            Some(REVISION),
            Some("pr"),
            &fixture.host(),
        )
        .expect("the judgment derives");
        assert_eq!(
            lookup(&report, "code").expect("an object"),
            Some(&Value::Integer(2u64.into())),
            "{name}"
        );
        assert_eq!(
            lookup(&report, "reason").expect("an object"),
            Some(&string(reason)),
            "{name}"
        );
        assert_eq!(
            lookup(&receipt, "executed").expect("an object"),
            Some(&Value::Array(Vec::new())),
            "{name}"
        );
    }
}

fn rerecorded(evidence: &Path, count: usize, read: &[&str]) {
    let built = recorded(&checkout(), read);
    fs::write(evidence.join("kani-list.d"), &built).expect("the record is written");
    for files in batch_files(count) {
        fs::write(evidence.join(format!("{}.d", files.stem())), &built)
            .expect("the batch's record is written");
    }
}

fn outcome(fixture: &Fixture) -> (Value, Value, Object) {
    let (report, receipt) = derive(
        &checkout(),
        &fixture.evidence,
        Some(REVISION),
        Some("pr"),
        &fixture.host(),
    )
    .expect("the judgment derives");
    let member = |key: &str| lookup(&report, key).expect("an object").cloned();
    let Some(Value::Object(inputs)) = lookup(&receipt, "inputs").expect("an object").cloned()
    else {
        panic!("the receipt binds its inputs");
    };
    (
        member("code").expect("a code"),
        member("reason").unwrap_or(Value::Null),
        inputs,
    )
}

#[test]
fn a_tracked_file_the_build_read_outside_the_packages_is_bound_and_scanned() {
    let top = checkout();
    let fixture = Fixture::new();
    fixture.identify();
    fixture.write_runs("pr", |names| verified(names, None));
    let expected = declaration(&top).expect("the declaration loads");
    let count = batches(&expected, Some("pr"))
        .expect("the profile cuts")
        .len();
    let plain = "crates/unit-test-attribute/src/lib.rs";
    rerecorded(&fixture.evidence, count, &[ROOT, plain]);
    let (code, reason, inputs) = outcome(&fixture);
    assert_eq!((code, reason), (Value::Integer(0u64.into()), Value::Null));
    let digest = sha256(&top.join(plain)).expect("the file hashes");
    assert_eq!(inputs.get(plain), Some(&string(&digest)));
    let spelling = "crates/kestrike-tools/src/kani/surface.rs";
    let text = fs::read_to_string(top.join(spelling)).expect("the source reads");
    let line = 1 + text
        .lines()
        .position(|line| line.contains("compiled(\"kanitool\")"))
        .expect("the source rule's code spells the namespace in one string");
    rerecorded(&fixture.evidence, count, &[ROOT, spelling]);
    let (code, reason, _) = outcome(&fixture);
    assert_eq!(code, Value::Integer(2u64.into()));
    assert_eq!(
        reason,
        string(&format!(
            "{spelling}:{line} spells kanitool, the attribute namespace Kani's macros expand to, \
             which reaches Kani without an admitted kani:: name"
        ))
    );
}

type Rewrite = fn(&Path) -> Option<String>;

#[test]
fn a_batch_whose_record_is_absent_or_names_another_input_refuses_by_the_batch() {
    let top = checkout();
    let expected = declaration(&top).expect("the declaration loads");
    let count = batches(&expected, Some("pr"))
        .expect("the profile cuts")
        .len();
    let last = batch_files(count).pop().expect("a batch");
    let name = format!("{}.d", last.stem());
    let place = crate::kani::located_batch(count, count);
    let other = "crates/kestrike/src/lib.rs.orig";
    let plants: [(Rewrite, String); 2] = [
        (
            |_| None,
            format!(
                "the evidence holds no {name}, Cargo's record of the inputs to the batch's \
                 build{place}"
            ),
        ),
        (
            |top| {
                Some(recorded(
                    top,
                    &[ROOT, TAKEN[0], "crates/kestrike/src/lib.rs.orig"],
                ))
            },
            format!(
                "{name} and kani-list.d name different inputs: '{}' stands in one of them \
                 alone, so the batch's build read other files than the listing's build{place}",
                top.join(other).display()
            ),
        ),
    ];
    for (plant, refusal) in plants {
        let fixture = Fixture::new();
        fixture.identify();
        fixture.write_runs("pr", |names| verified(names, None));
        let (code, reason, _) = outcome(&fixture);
        assert_eq!((code, reason), (Value::Integer(0u64.into()), Value::Null));
        let path = fixture.evidence.join(&name);
        fs::remove_file(&path).expect("the batch's record is removed");
        if let Some(text) = plant(&top) {
            fs::write(&path, text).expect("the batch's record is written");
        }
        let (code, reason, inputs) = outcome(&fixture);
        assert_eq!(
            (code, reason),
            (Value::Integer(2u64.into()), string(&refusal))
        );
        assert!(
            inputs.get("kani-list.d").is_some(),
            "a refused receipt binds the record"
        );
    }
}

#[test]
fn a_failed_check_in_a_later_batch_is_a_mismatch_that_names_the_batch_and_credits_no_harness() {
    let fixture = Fixture::new();
    fixture.identify();
    let expected = declaration(&checkout()).expect("the declaration loads");
    let planned = batches(&expected, Some("pr")).expect("the profile cuts");
    let failing = planned.last().expect("a batch")[0].clone();
    fixture.write_runs("pr", |names| verified(names, Some(&failing)));
    let refused = judge(
        &checkout(),
        &super::super::evidence::Evidence::new(&fixture.evidence),
        &expected,
        &crate::genmc::refusal::read_json(&fixture.evidence.join("identity.json"))
            .expect("the identity reads"),
        Some("pr"),
        Some(REVISION),
        &fixture.host(),
    );
    let count = planned.len();
    let checks = expected.harnesses[&failing]
        .checks
        .clone()
        .expect("a count");
    match refused {
        Err(crate::genmc::refusal::Error::Refusal(refusal)) => {
            assert_eq!(refusal.code(), crate::genmc::refusal::Code::Mismatch);
            assert_eq!(
                refusal.reason(),
                format!("{failing} fails 1 of {checks} checks (batch {count} of {count})")
            );
        }
        other => panic!(
            "{:?}",
            other
                .map(|results| results.len())
                .map_err(|error| error.to_string())
        ),
    }
    let (report, receipt) = derive(
        &checkout(),
        &fixture.evidence,
        Some(REVISION),
        Some("pr"),
        &fixture.host(),
    )
    .expect("the judgment derives");
    assert_eq!(
        lookup(&report, "credited").expect("an object"),
        Some(&Value::Bool(false))
    );
    assert_eq!(
        lookup(&receipt, "executed").expect("an object"),
        Some(&Value::Array(Vec::new()))
    );
}

#[test]
fn a_judgment_away_from_the_host_reads_no_install_and_one_on_the_host_refuses_another_provisioned_pair()
 {
    let fixture = Fixture::new();
    fixture.identify();
    fixture.write_runs("pr", |names| verified(names, None));
    fs::remove_dir_all(fixture.home.join("kani-0.68.0/bin")).expect("the programs go");
    let top = checkout();
    let (away, _) = derive(
        &top,
        &fixture.evidence,
        Some(REVISION),
        Some("pr"),
        &Host::Away,
    )
    .expect("the judgment derives");
    assert_eq!(
        lookup(&away, "code").expect("an object"),
        Some(&Value::Integer(0u64.into())),
        "{}",
        json::line(&away)
    );
    let (on, _) = derive(
        &top,
        &fixture.evidence,
        Some(REVISION),
        Some("pr"),
        &fixture.host(),
    )
    .expect("the judgment derives");
    let reason = lookup(&on, "reason").expect("an object").cloned();
    assert_eq!(
        reason,
        Some(string(&format!(
            "the Kani bundle at {} changed since the identity was taken",
            fixture.home.join("kani-0.68.0").display()
        )))
    );
    let other = fixture.scratch.0.join("other");
    let host = Host::Lane {
        kani_home: &other,
        cargo_kani: &fixture.cargo_kani,
    };
    let (elsewhere, _) = derive(&top, &fixture.evidence, Some(REVISION), Some("pr"), &host)
        .expect("the judgment derives");
    let Some(Value::String(reason)) = lookup(&elsewhere, "reason").expect("an object") else {
        panic!("a refusal");
    };
    assert!(
        reason.to_string().starts_with("the Kani identity names "),
        "{reason}"
    );
}

#[test]
fn a_judgment_that_cannot_read_a_manifest_derives_a_report_and_a_receipt_of_what_it_can_read() {
    let scratch = Scratch::new("kani-judge-unread");
    let top = scratch.0.join("top");
    for name in [
        crate::kani::EXPECTED,
        crate::kani::VERUS,
        crate::kani::INVENTORY,
    ] {
        let to = top.join(name);
        fs::create_dir_all(to.parent().expect("a declaration has a directory"))
            .expect("the directory is made");
        fs::copy(checkout().join(name), &to).expect("the declaration is copied");
    }
    fs::create_dir(top.join("Cargo.toml")).expect("a directory takes the manifest's name");
    let evidence = scratch.0.join("evidence");
    let (report, receipt) = derive(&top, &evidence, Some(REVISION), Some("pr"), &Host::Away)
        .expect("a refused judgment derives its report");
    assert_eq!(
        lookup(&report, "code").expect("an object"),
        Some(&Value::Integer(2u64.into()))
    );
    let Some(Value::Object(inputs)) = lookup(&receipt, "inputs").expect("an object") else {
        panic!("the receipt binds its inputs");
    };
    let bound: Vec<String> = inputs.iter().map(|(name, _)| name.to_string()).collect();
    assert_eq!(
        bound,
        [
            crate::kani::EXPECTED,
            crate::kani::VERUS,
            crate::kani::INVENTORY
        ]
    );
    let credited = inputs_of(&top, &evidence, true);
    assert!(
        matches!(credited, Err(crate::genmc::refusal::Error::Os(_))),
        "a credited receipt binds every committed input: {credited:?}"
    );
}

fn inputs_of(
    top: &Path,
    evidence: &Path,
    credited: bool,
) -> Result<Object, crate::genmc::refusal::Error> {
    super::inputs(top, &Evidence::new(evidence), credited)
}
