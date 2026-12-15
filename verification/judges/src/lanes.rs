use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::phase::Bounds;
use crate::words::{name, test_path};
use crate::{Judged, refuse};

pub const TOOLCHAIN: &str = "+1.99.0";

pub struct Probe {
    pub name: &'static str,
    pub tool: &'static str,
    pub argv: Vec<String>,
    pub version: fn(&str) -> Option<(&str, &str)>,
}

pub struct Plan {
    pub env: Vec<(String, String)>,
    pub probes: Vec<Probe>,
    pub binding: Binding,
    pub build: Vec<String>,
    pub run: Vec<String>,
    pub path: String,
}

/// `Kind` selects the library target or a named test target in `Binding::package`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Lib,
    Test(String),
}

pub struct Binding {
    pub argv: Vec<String>,
    pub package: String,
    pub kind: Kind,
}

pub const BINDING: &str = "cargo-metadata";

fn lib_kind(kind: &str) -> bool {
    kind.ends_with("lib") || kind == "proc-macro"
}

/// `bound` returns the file stem of the test binary of `binding.kind` in `binding.package`
/// from the metadata probe's output. `bound` requires exactly one package named
/// `binding.package`. `Kind::Lib` requires exactly one library target in that package.
/// `Kind::Test(test)` requires exactly one test target named `test` across all packages in the
/// probe output, and `binding.package` must own it.
pub fn bound(binding: &Binding, out: &str) -> Judged<String> {
    let unparsed = |why: &str| refuse(format!("the {BINDING} probe's output {why}"));
    let value: Value = serde_json::from_str(out).map_err(|_| unparsed("is no JSON document"))?;
    let packages = value
        .get("packages")
        .and_then(Value::as_array)
        .ok_or_else(|| unparsed("holds no packages list"))?;
    let mut found = Vec::new();
    let mut members = 0usize;
    for package in packages {
        let name = package.get("name").and_then(Value::as_str);
        let targets = package.get("targets").and_then(Value::as_array);
        let (Some(name), Some(targets)) = (name, targets) else {
            return Err(unparsed("holds a package with no name or targets"));
        };
        members += usize::from(name == binding.package);
        for target in targets {
            let title = target.get("name").and_then(Value::as_str);
            let kinds = target.get("kind").and_then(Value::as_array);
            let (Some(title), Some(kinds)) = (title, kinds) else {
                return Err(unparsed("holds a target with no name or kind"));
            };
            let kinds: Option<Vec<&str>> = kinds.iter().map(Value::as_str).collect();
            let kinds = kinds.ok_or_else(|| unparsed("holds a target kind that is no string"))?;
            let wanted = match &binding.kind {
                Kind::Lib => kinds.iter().any(|kind| lib_kind(kind)),
                Kind::Test(_) => kinds.contains(&"test"),
            };
            if wanted {
                found.push((name, title.replace('-', "_")));
            }
        }
    }
    let package = &binding.package;
    if members != 1 {
        return Err(refuse(format!(
            "the workspace holds {members} members named {package}"
        )));
    }
    let stem = match &binding.kind {
        Kind::Test(test) => test.replace('-', "_"),
        Kind::Lib => {
            let own: Vec<&String> = (found.iter())
                .filter(|(owner, _)| *owner == package.as_str())
                .map(|(_, stem)| stem)
                .collect();
            match own.as_slice() {
                [one] => (*one).clone(),
                [] => return Err(refuse(format!("{package} holds no lib target"))),
                many => {
                    return Err(refuse(format!(
                        "{package} holds {} lib targets",
                        many.len()
                    )));
                }
            }
        }
    };
    let owners: Vec<&str> = (found.iter())
        .filter(|(_, title)| *title == stem)
        .map(|(owner, _)| *owner)
        .collect();
    match (&binding.kind, owners.as_slice()) {
        (_, [owner]) if *owner == package.as_str() => Ok(stem),
        (Kind::Test(test), []) => Err(refuse(format!("no member holds a test target {test}"))),
        (Kind::Test(test), [owner]) => Err(refuse(format!(
            "the test target {test} belongs to {owner}, not {package}"
        ))),
        (_, many) => Err(refuse(format!(
            "{} targets answer the row's target in the workspace",
            many.len()
        ))),
    }
}

impl Plan {
    pub fn command(&self) -> Value {
        let env: BTreeMap<&str, &str> = self
            .env
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let mut phases: BTreeMap<&str, &[String]> = self
            .probes
            .iter()
            .map(|probe| (probe.name, probe.argv.as_slice()))
            .collect();
        phases.insert(BINDING, &self.binding.argv);
        phases.insert("build", &self.build);
        phases.insert("run", &self.run);
        json!({ "env": env, "phases": phases })
    }
}

pub struct Lane {
    pub name: &'static str,
    pub selectors: &'static [&'static str],
    pub bounds: Bounds,
    pub plan: fn(&BTreeMap<String, String>) -> Judged<Plan>,
}

pub(crate) fn words(text: &[&str]) -> Vec<String> {
    text.iter().map(|word| word.to_string()).collect()
}

fn second_word<'a>(out: &'a str, tool: &str) -> Option<(&'a str, &'a str)> {
    let line = out.strip_suffix('\n').filter(|line| !line.contains('\n'))?;
    let mut words = line.split(' ');
    (words.next() == Some(tool)).then_some(())?;
    Some((line, words.next()?))
}

fn cargo_version(out: &str) -> Option<(&str, &str)> {
    second_word(out, "cargo")
}

fn rustc_version(out: &str) -> Option<(&str, &str)> {
    second_word(out, "rustc")
}

fn loom_version(out: &str) -> Option<(&str, &str)> {
    let mut lines = out.strip_suffix('\n')?.split('\n');
    let line = lines.next()?;
    if !lines.all(|edge| edge.starts_with('[') && edge.ends_with(']')) {
        return None;
    }
    match line.split(' ').collect::<Vec<_>>().as_slice() {
        ["loom", version] => Some((line, version.strip_prefix('v')?)),
        _ => None,
    }
}

fn versions() -> Vec<Probe> {
    vec![
        Probe {
            name: "cargo-version",
            tool: "cargo",
            argv: words(&["cargo", TOOLCHAIN, "--version"]),
            version: cargo_version,
        },
        Probe {
            name: "rustc-version",
            tool: "rustc",
            argv: words(&["rustc", TOOLCHAIN, "--version"]),
            version: rustc_version,
        },
    ]
}

pub fn selected<'a>(chosen: &'a BTreeMap<String, String>, flag: &str) -> &'a str {
    chosen.get(flag).map(String::as_str).unwrap_or_default()
}

fn package(chosen: &BTreeMap<String, String>) -> Judged<&str> {
    let package = selected(chosen, "--package");
    name(package, true)
        .then_some(package)
        .ok_or_else(|| refuse(format!("{package} is no package name")))
}

fn path(chosen: &BTreeMap<String, String>) -> Judged<&str> {
    let path = selected(chosen, "--test");
    test_path(path)
        .then_some(path)
        .ok_or_else(|| refuse(format!("{path} is no test path")))
}

fn env(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect()
}

fn phases(base: &[&str], tail: &[&str]) -> (Vec<String>, Vec<String>) {
    let build = [base, &["--no-run"]].concat();
    let run = [base, &["--"], tail].concat();
    (words(&build), words(&run))
}

fn binding(package: &str, kind: Kind) -> Binding {
    let argv = [
        "cargo",
        TOOLCHAIN,
        "metadata",
        "--locked",
        "--no-deps",
        "--format-version",
        "1",
    ];
    Binding {
        argv: words(&argv),
        package: package.to_owned(),
        kind,
    }
}

fn workspace(chosen: &BTreeMap<String, String>) -> Judged<Plan> {
    let package = package(chosen)?;
    let path = path(chosen)?;
    let target = selected(chosen, "--target");
    let (selector, kind): (&[&str], Kind) = match target.strip_prefix("test:") {
        None if target == "lib" => (&["--lib"], Kind::Lib),
        Some(test) if name(test, true) => (&["--test", test], Kind::Test(test.to_owned())),
        _ => return Err(refuse(format!("{target} is neither lib nor test:NAME"))),
    };
    let base = [
        &["cargo", TOOLCHAIN, "test", "--locked", "--workspace"],
        selector,
    ]
    .concat();
    let (build, run) = phases(
        &base,
        &["--exact", path, "--test-threads=1", "--show-output"],
    );
    Ok(Plan {
        env: env(&[
            ("CARGO_PROFILE_DEV_OPT_LEVEL", "1"),
            ("CARGO_PROFILE_DEV_DEBUG", "line-tables-only"),
            ("CARGO_PROFILE_DEV_BUILD_OVERRIDE_DEBUG", "line-tables-only"),
            ("KESTRIKE_REQUIRE_BODY", "1"),
        ]),
        probes: versions(),
        binding: binding(package, kind),
        build,
        run,
        path: path.to_owned(),
    })
}

fn loom(chosen: &BTreeMap<String, String>) -> Judged<Plan> {
    let package = package(chosen)?;
    let path = path(chosen)?;
    let module = selected(chosen, "--module");
    let segments: Vec<&str> = path.split("::").collect();
    if !name(module, false) || !segments[..segments.len() - 1].contains(&module) {
        return Err(refuse(format!(
            "{module} is no module of the test path {path}"
        )));
    }
    let mut probes = versions();
    let tree = [
        "cargo", TOOLCHAIN, "tree", "--locked", "-p", package, "-i", "loom",
    ];
    probes.push(Probe {
        name: "loom-tree",
        tool: "loom",
        argv: words(&[&tree[..], &["--target", "all", "--depth", "0"]].concat()),
        version: loom_version,
    });
    let base = [
        "cargo",
        TOOLCHAIN,
        "test",
        "--locked",
        "-p",
        package,
        "--lib",
        "--release",
        module,
    ];
    let (build, run) = phases(&base, &["--exact", path, "--show-output"]);
    Ok(Plan {
        env: env(&[
            ("RUSTFLAGS", "--cfg loom"),
            ("CARGO_PROFILE_RELEASE_CODEGEN_UNITS", "16"),
        ]),
        probes,
        binding: binding(package, Kind::Lib),
        build,
        run,
        path: path.to_owned(),
    })
}

pub const WORKSPACE: Lane = Lane {
    name: "workspace",
    selectors: &["--package", "--target", "--test"],
    bounds: Bounds {
        probe: 60,
        copy: 600,
        build: 1200,
        run: 1200,
        grace: 10,
    },
    plan: workspace,
};

pub const LOOM: Lane = Lane {
    name: "loom",
    selectors: &["--package", "--module", "--test"],
    bounds: Bounds {
        probe: 60,
        copy: 600,
        build: 1200,
        run: 3600,
        grace: 10,
    },
    plan: loom,
};

#[cfg(test)]
#[path = "lanes_tests.rs"]
mod tests;
