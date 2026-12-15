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
    pub build: Vec<String>,
    pub run: Vec<String>,
    pub stem: String,
    pub path: String,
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

fn second_word(out: &str) -> Option<(&str, &str)> {
    let line = out.strip_suffix('\n').filter(|line| !line.contains('\n'))?;
    Some((line, line.split(' ').nth(1)?))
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
            version: second_word,
        },
        Probe {
            name: "rustc-version",
            tool: "rustc",
            argv: words(&["rustc", TOOLCHAIN, "--version"]),
            version: second_word,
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

fn workspace(chosen: &BTreeMap<String, String>) -> Judged<Plan> {
    let package = package(chosen)?;
    let path = path(chosen)?;
    let target = selected(chosen, "--target");
    let (selector, stem): (&[&str], &str) = match target.strip_prefix("test:") {
        None if target == "lib" => (&["--lib"], package),
        Some(test) if name(test, true) => (&["--test", test], test),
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
        build,
        run,
        stem: stem.replace('-', "_"),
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
        build,
        run,
        stem: package.replace('-', "_"),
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
