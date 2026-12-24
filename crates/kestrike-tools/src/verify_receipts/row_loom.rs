//! [`Loom`] judges one `loom` job record or exact tests of the library target that holds the
//! judge's module, using a lane run of that module.

use std::ffi::OsString;
use std::path::Path;

use super::admit::{Checkout, INVENTORY};
use super::command::judged;
use super::evidence::{named, opened, read_open};
use super::fault::Fault;
use super::pointer_links::{Selection, record, texts};
use super::row::{Arm, Run, Verdict};
use super::row_copy::Scratch;
use super::row_receipt::refusal;
use super::row_workspace::{
    Build, CONCISE, LIBRARY, Rerun, borne, entries, housed, inherited, listing, pin, rerun,
    rerunnable, stepped, unlocked, unrerunnable, workflow,
};
use crate::environ::{self, Environ};
use crate::json::{Text, Value};
use crate::python::hexdigest;
use crate::tools::cargo_config::{LIMIT, merged};
use crate::tools::weaken_orderings::{TERM, loom_entries};

#[cfg(test)]
#[path = "row_loom_tests.rs"]
mod tests;

pub(super) struct Loom;

pub(super) const LOOM: &str = "loom";
const LOOM_VARIABLE_PREFIX: &str = "LOOM_";
const LANE_ENVIRONMENT_RECORD: &str = "loom-env.txt";
const LOOM_PIN_LINE: &str = "- loom v";
const RECORD_LIMIT: u64 = 1 << 16;
const BEHIND_THE_LANE: &str = "no verdict on the lane's run, whose Cargo configuration differs behind its steps from the one read ahead of them";
const HOSTED_STEPS: [&str; 2] = [
    "exec timeout --kill-after=60s 90m bash scripts/rust-lane.sh loom \"$1\"",
    "exec bash scripts/rust-lane.sh summary loom \"$1\"",
];
const WORKFLOW_VALUES: [&str; 5] = [
    "STABLE",
    "NIGHTLY",
    "LOOM",
    "CARGO_BUILD_JOBS",
    "RUST_TEST_THREADS",
];
const RERUN_BUILD: Build = Build {
    reproducer_words: &["--release", "--watchdog", "3600"],
    lane_variables: |environ| {
        let setting = |name: &OsString| {
            let prefix = LOOM_VARIABLE_PREFIX.as_bytes();
            name.as_encoded_bytes().starts_with(prefix)
        };
        environ.retain(|(name, _)| !setting(name));
        environ::remove(environ, "CARGO_ENCODED_RUSTFLAGS");
        environ::set(environ, "RUSTFLAGS", "--cfg loom".into());
    },
};

fn held<'a>(value: &'a Value, name: &str) -> Option<&'a Value> {
    match value {
        Value::Object(members) => members.get(name),
        _ => None,
    }
}

/// `library` returns the one package of the inventory that lists the declared target of the
/// Loom module `module`, and that target. It returns an error unless the inventory declares
/// a target for `module` and exactly one package lists that target.
pub(super) fn library<'a>(
    inventory: &'a Value,
    module: &str,
) -> Result<(&'a str, &'a str), String> {
    let declared = held(inventory, LOOM).and_then(|loom| held(loom, module));
    let target = match declared.and_then(|declared| held(declared, "target")) {
        Some(Value::String(target)) => target.to_str(),
        _ => None,
    };
    let Some(target) = target else {
        return Err(format!(
            "{INVENTORY} declares no Loom module {module} with a target"
        ));
    };
    let lists = |listed: &Value| {
        texts(held(listed, "targets")).is_some_and(|targets| targets.contains(&target))
    };
    let packages: Vec<&str> = match held(inventory, "ordinary") {
        Some(Value::Object(packages)) => {
            let holders = packages.iter().filter(|(_, listed)| lists(listed));
            holders.filter_map(|(name, _)| name.to_str()).collect()
        }
        _ => Vec::new(),
    };
    match packages[..] {
        [package] => Ok((package, target)),
        _ => Err(format!(
            "{} packages of {INVENTORY} list the target {target} of the Loom module {module}, not one",
            packages.len()
        )),
    }
}

fn recorded(evidence: &Path, name: &str) -> Result<Option<Vec<u8>>, Fault> {
    match opened(evidence, name)? {
        Some(file) => read_open(file, &named(evidence, name), RECORD_LIMIT).map(Some),
        None => Ok(None),
    }
}

fn loom_version(receipt: &Value) -> Option<&str> {
    let tool = held(receipt, "tool")?;
    let pins = texts(held(tool, "provenance"))?;
    let mut versions = pins
        .iter()
        .filter_map(|line| line.strip_prefix(LOOM_PIN_LINE));
    let version = versions.next().filter(|_| versions.next().is_none())?;
    let plain = |c: char| c.is_ascii_alphanumeric() || ".+-".contains(c);
    (!version.is_empty() && version.chars().all(plain)).then_some(version)
}

fn overridden(config: &Value) -> Option<String> {
    if !matches!(held(config, "env"), None | Some(Value::Object(_))) {
        let unread = "the env table of the Cargo configuration in effect for the scratch copy reads as no table, so no LOOM_ entry of it is ruled out";
        return Some(unread.to_owned());
    }
    let entries = loom_entries(config);
    let named: Vec<String> = entries.iter().map(Text::repr).collect();
    (!named.is_empty()).then(|| {
        format!(
            "a Cargo configuration file in effect for the scratch copy sets {} in its env table, which Cargo gives each test it starts, so Loom would search under other bounds than the models set; take the entry out of the configuration file that holds it",
            named.join(", ")
        )
    })
}

fn configured(environ: &Environ, tree: &Path, at: &str) -> Result<(), Fault> {
    let stable = environ::get(environ, "STABLE").map(OsString::as_os_str);
    let config = merged(environ, tree.as_os_str(), stable, LIMIT).map_err(|unread| {
        refusal(format!(
            "{at}: the Cargo configuration in effect for the scratch copy cannot be read, so no LOOM_ entry of its env table is ruled out: {unread}"
        ))
    })?;
    match overridden(&Value::Object(config)) {
        Some(why) => Err(refusal(format!("{at}: {why}"))),
        None => Ok(()),
    }
}

fn bound(listing: &Value, package: &str, target: &str, module: &str) -> Result<String, Fault> {
    let own = borne(listing, package, LIBRARY)?;
    if own == target {
        return Ok(own);
    }
    Err(refusal(format!(
        "the library of the package {package} reports its tests under the name {own} at the judged commit, and {INVENTORY} declares the target {target} for the Loom module {module}"
    )))
}

fn bracketed(
    mut reading: impl FnMut(&str) -> Result<(), Fault>,
    lane: impl FnOnce() -> Result<Option<String>, Fault>,
) -> Result<Option<String>, Fault> {
    reading("no lane run")?;
    let stopped = lane()?;
    if stopped.is_none() {
        reading(BEHIND_THE_LANE)?;
    }
    Ok(stopped)
}

fn reruns<'a>(run: &Run<'a>, package: &'a str) -> Result<Vec<Rerun<'a>>, Fault> {
    let tests: Vec<&'a str> = match &run.judge.selection {
        Selection::Exact { tests, .. } => tests.clone(),
        Selection::Record(id) => {
            let own = record(&run.checkout.catalog, id)?;
            let tests = own.and_then(|own| texts(held(own, "tests")));
            tests.unwrap_or_default()
        }
    };
    let tests = tests.into_iter().map(|test| Rerun {
        package,
        target: LIBRARY,
        test,
    });
    rerunnable(run, tests.collect())
}

impl Arm for Loom {
    fn jobs(&self) -> &'static [&'static str] {
        &[LOOM]
    }

    fn exact(&self) -> bool {
        true
    }

    fn entry(&self, _checkout: &Checkout<'_>, name: &str) -> Result<String, Fault> {
        Ok(format!("{name} ... ok"))
    }

    fn search(
        &self,
        evidence: &Path,
        receipt: &Value,
        clean_tree: bool,
    ) -> Result<Option<String>, Fault> {
        let unstated = |why: &str| {
            refusal(format!(
                "the lane run states no effective search of Loom, so it gives no verdict: {why}"
            ))
        };
        let Some(version) = loom_version(receipt) else {
            let why = "the receipt's tool provenance names no one version of Loom, the line `- loom v<version>` of pins.txt";
            return Err(unstated(why));
        };
        let kept = recorded(evidence, LANE_ENVIRONMENT_RECORD)?;
        let bound =
            held(receipt, "inputs").and_then(|inputs| held(inputs, LANE_ENVIRONMENT_RECORD));
        let kept = match (kept, bound) {
            (None, _) => {
                let why = "the evidence holds no loom-env.txt, in which the lane records the LOOM_ variables its environment kept";
                return Err(unstated(why));
            }
            (Some(_), None) => {
                let why = "the lane's receipt binds no digest of loom-env.txt, so the record that the evidence holds is none that the receipt's run is held to";
                return Err(unstated(why));
            }
            (Some(kept), Some(bound)) => match bound {
                Value::String(digest) if *digest == hexdigest(&kept).as_str() => kept,
                _ => {
                    let why = "loom-env.txt is not the file whose digest the lane's receipt binds: the record changed behind the receipt";
                    return Err(unstated(why));
                }
            },
        };
        if !kept.is_empty() {
            let why = "loom-env.txt holds a LOOM_ variable that the lane's environment kept, under which Loom searches otherwise than the models set";
            return Err(unstated(why));
        }
        let cargo = match clean_tree {
            true => ", and none in Cargo's env table ahead of and behind the lane's steps",
            false => "; Cargo's env table unread",
        };
        Ok(Some(format!(
            "search loom v{version}: no LOOM_ variable in the lane's environment{cargo}"
        )))
    }

    fn recipe(
        &self,
        run: &Run<'_>,
        copy: &Scratch<'_>,
        evidence: &Path,
    ) -> Result<Option<String>, Fault> {
        let module = run.judge.module.unwrap_or_default();
        let mut environ = inherited(run.environ)?;
        housed(&mut environ, run.environ, &copy.fresh("home")?);
        environ::set(&mut environ, "EVIDENCE", evidence.into());
        for (name, value) in TERM.into_iter().chain([CONCISE]) {
            environ::set(&mut environ, name, value.into());
        }
        let stated = entries(&workflow(run)?)?;
        for name in WORKFLOW_VALUES {
            environ::set(&mut environ, name, pin(&stated, name)?.into());
        }
        let tree = copy.tree();
        unlocked(&environ, &tree)?;
        let stopped = bracketed(
            |at| configured(&environ, &tree, at),
            || stepped(copy, &environ, &HOSTED_STEPS, Some(module)),
        )?;
        if stopped.is_some() {
            return Ok(stopped);
        }
        let checkout = Checkout::read(&tree)?;
        let (job, module) = (Text::from(LOOM), Text::from(module));
        let revision = Text::from(run.commit);
        let lane = ("receipt", &job, Some(&module), evidence, None, false);
        judged(&checkout, lane, Vec::new(), &revision, &environ)?;
        Ok(None)
    }

    fn planned(
        &self,
        run: &Run<'_>,
        mutant: bool,
    ) -> Result<Result<Option<String>, String>, Fault> {
        let module = run.judge.module.unwrap_or_default();
        let (package, target) = library(&run.checkout.inventory, module).map_err(refusal)?;
        let exact = match &run.judge.selection {
            Selection::Exact {
                package: named,
                target: word,
                ..
            } if *named != package || *word != LIBRARY => {
                return Err(refusal(format!(
                    "the lane's run of the module {module} reports the library of the package {package} alone: a judge of exact tests of the lane names --package {package} --target {LIBRARY}, and this one names {named} {word}"
                )));
            }
            Selection::Exact { .. } => true,
            Selection::Record(_) if !mutant => return Ok(Ok(None)),
            Selection::Record(_) => false,
        };
        if mutant {
            reruns(run, package)?;
        }
        let listed = Scratch::within(run.top, run.environ, run.commit, |copy| listing(run, copy))?;
        let listing = match listed {
            Ok(listing) => listing,
            Err(interrupted) => return Ok(Err(interrupted)),
        };
        let own = bound(&listing, package, target, module)?;
        match unrerunnable(&listing, package, LIBRARY).filter(|_| mutant) {
            Some(reason) => Err(refusal(reason)),
            None => Ok(Ok(exact.then_some(own))),
        }
    }

    fn mutant(&self, run: &Run<'_>) -> Result<Result<Verdict, String>, Fault> {
        let module = run.judge.module.unwrap_or_default();
        let (package, _) = library(&run.checkout.inventory, module).map_err(refusal)?;
        let tests = reruns(run, package)?;
        Scratch::within(run.top, run.environ, run.commit, |copy| {
            rerun(run, copy, &tests, &RERUN_BUILD).map(Ok)
        })
    }
}
