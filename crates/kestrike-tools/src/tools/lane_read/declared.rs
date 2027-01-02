//! The lane script's reads of its declarations: the test inventory and the checkers' registries.
//! Each function returns the standard output of one read of the inventory or the registry at the
//! path it is given, and a declaration of another form than
//! the read takes is a refusal, so a lane takes a value only from a declaration that holds it.

use std::ffi::OsStr;

use crate::genmc::input::contains;
use crate::json::{self, Value};
#[cfg(target_os = "linux")]
use crate::judge_quint::hosted;
use crate::python::{sorted, str_3_9, truthy, type_name};
use crate::text::Text;
use crate::tools::json_field::document::{
    Stop, backslashed, get, iterate, join, load, member, members, object, parse, print, printing,
    string, utf8,
};

/// The inventory's path from the lane's working directory, the checkout's top.
pub const INVENTORY: &str = "scripts/test-inventory.json";

/// The names of the inventory's Loom modules in ascending order, as one JSON array on a line
/// with `, ` between each two and each non-ASCII character as an escape.
///
/// # Errors
///
/// `loom_modules` refuses an inventory without `loom`, a `loom` that holds no items and items
/// that have no order.
pub fn loom_modules(inventory: &OsStr) -> Result<String, Stop> {
    let inventory = load(inventory)?;
    let loom = members(&inventory, &["loom"])?;
    let names = iterate(loom, "the inventory's loom")?.into_owned();
    let names = sorted(names).map_err(|pair| {
        Stop::refused(format!(
            "the Loom modules have no order: a {} beside a {}",
            type_name(&pair.later),
            type_name(&pair.earlier)
        ))
    })?;
    Ok(format!("{}\n", json::line(&Value::Array(names))))
}

/// The qualified lane `lane`'s crate, its target, `--ignored` where the lane declares its cases
/// ignored and an empty line where it does not, the `harness` of the JSON object `harness`, and
/// each test of each row in order, one a line.
///
/// # Errors
///
/// `qualified` refuses an inventory without the lane or without one of the lane's members, a
/// `harness` that is no JSON object with that member, and rows or tests that hold no items.
pub fn qualified(inventory: &OsStr, lane: &Text, harness: &Text) -> Result<String, Stop> {
    let inventory = load(inventory)?;
    let lane = member(members(&inventory, &["qualified"])?, lane)?;
    let (name, target) = (members(lane, &["crate"])?, members(lane, &["target"])?);
    let ignored = truthy(members(lane, &["ignored"])?);
    let ignored = Value::String(Text::from(if ignored { "--ignored" } else { "" }));
    let harness = parse(&utf8(harness)?, "the harness")?;
    let mut values = vec![name, target, &ignored, members(&harness, &["harness"])?];
    let rows = iterate(members(lane, &["rows"])?, "the lane's rows")?;
    let mut tests = Vec::new();
    for row in rows.iter() {
        tests.push(iterate(members(row, &["tests"])?, "a row's tests")?);
    }
    values.extend(tests.iter().flat_map(|tests| tests.iter()));
    printing(|out| print(out, &values, "\n"))
}

/// The architecture the qualified lane `lane` declares and its features, joined by spaces.
///
/// # Errors
///
/// `isa` refuses an inventory without the lane, a lane without `arch` or `features`, and
/// features that are no strings.
pub fn isa(inventory: &OsStr, lane: &Text) -> Result<String, Stop> {
    let inventory = load(inventory)?;
    let lane = member(members(&inventory, &["qualified"])?, lane)?;
    let arch = members(lane, &["arch"])?;
    let features = join(" ", members(lane, &["features"])?, "the lane's features")?;
    printing(|out| print(out, &[arch, &Value::String(features)], " "))
}

/// The one crate of the inventory whose ordinary targets include the target the Loom module
/// `module` declares. Where another count of crates holds it, the exit is 1 and standard error
/// names the module, its target and the count.
///
/// # Errors
///
/// `loom_crate` refuses an inventory whose `loom` or whose module's entry is no object, whose
/// `ordinary` is no object, and a crate's entry without `targets`.
pub fn loom_crate(inventory: &OsStr, module: &Text) -> Result<String, Stop> {
    let inventory = load(inventory)?;
    let loom = object(members(&inventory, &["loom"])?, "a module")?;
    let target = match loom.get_text(module) {
        Some(entry) => get(entry, "target")?,
        None => None,
    };
    let target = target.unwrap_or(&Value::Null);
    let ordinary = object(members(&inventory, &["ordinary"])?, "the crates")?;
    let mut crates = Vec::new();
    for (name, declared) in ordinary.iter() {
        let targets = members(declared, &["targets"])?;
        if contains(targets, "a crate's targets", target, "the module's target")
            .map_err(|error| Stop::refused(error.to_string()))?
        {
            crates.push(name);
        }
    }
    let [name] = crates.as_slice() else {
        return Err(Stop::exit(
            1,
            &format!(
                "Loom module {} declares target {}, which {} crates of the inventory hold",
                backslashed(module),
                backslashed(&str_3_9(target)),
                crates.len()
            ),
        ));
    };
    printing(|out| print(out, &[&Value::String((*name).clone())], " "))
}

/// Each Miri control of the inventory on a line: its test, a tab and its diagnostic.
///
/// # Errors
///
/// `miri_controls` refuses an inventory without `miri` and its `controls`, and a control
/// without `test` or `diagnostic`, behind the lines of the controls ahead of it.
pub fn miri_controls(inventory: &OsStr) -> Result<String, Stop> {
    let inventory = load(inventory)?;
    let controls = members(&inventory, &["miri", "controls"])?;
    printing(|out| {
        for control in iterate(controls, "the Miri controls")?.iter() {
            let test = members(control, &["test"])?;
            print(out, &[test, members(control, &["diagnostic"])?], "\t")?;
        }
        Ok(())
    })
}

/// The seconds the fuzz lane `lane` declares for its targets `frame`, `campaign`, `record` and
/// `wire`, in that order on one line.
///
/// # Errors
///
/// `fuzz_seconds` refuses an inventory without the lane or its rows, a row without `target` or
/// `seconds`, a target that is a list or an object, and a lane that lacks one of the four.
pub fn fuzz_seconds(inventory: &OsStr, lane: &Text) -> Result<String, Stop> {
    let inventory = load(inventory)?;
    let lane = member(members(&inventory, &["qualified"])?, lane)?;
    let mut seconds = Vec::new();
    for row in iterate(members(lane, &["rows"])?, "the lane's rows")?.iter() {
        let target = members(row, &["target"])?;
        if matches!(target, Value::Array(_) | Value::Object(_)) {
            return Err(Stop::refused(format!(
                "a row's target is a {}, which names no target",
                type_name(target)
            )));
        }
        let declared = members(row, &["seconds"])?.clone();
        if let Value::String(name) = target {
            seconds.retain(|(held, _)| held != name);
            seconds.push((name.clone(), declared));
        }
    }
    let mut values = Vec::new();
    for target in ["frame", "campaign", "record", "wire"] {
        let found = seconds.iter().find(|(name, _)| *name == target);
        let (_, declared) =
            found.ok_or_else(|| Stop::refused(format!("no row declares the target {target}")))?;
        values.push(declared);
    }
    printing(|out| print(out, &values, " "))
}

/// The Verus archive's URL and SHA-256, the toolchain and the version that the registry at
/// `registry` declares under `verus`, on one line.
///
/// # Errors
///
/// `verus` refuses a registry without one of the four.
pub fn verus(registry: &OsStr) -> Result<String, Stop> {
    let registry = load(registry)?;
    let verus = members(&registry, &["verus"])?;
    let values = [
        members(verus, &["archive", "url"])?,
        members(verus, &["archive", "sha256"])?,
        members(verus, &["toolchain"])?,
        members(verus, &["version"])?,
    ];
    printing(|out| print(out, &values, " "))
}

/// The URLs of the JDK and of the TLA+ tools jar that the registry at `registry` declares, on
/// one line.
///
/// # Errors
///
/// `tlc_urls` refuses a registry without one of the two.
pub fn tlc_urls(registry: &OsStr) -> Result<String, Stop> {
    let registry = load(registry)?;
    let values = [
        members(&registry, &["java", "url"])?,
        members(&registry, &["jar", "url"])?,
    ];
    printing(|out| print(out, &values, " "))
}

/// The two lines `sha256sum --check` reads for the TLC archives: the JDK's declared SHA-256 and
/// `jdk.tar.gz`, then the jar's and `tla2tools.jar`.
///
/// # Errors
///
/// `tlc_digests` refuses a registry without the JDK's digest, and one without the jar's behind
/// the JDK's line.
pub fn tlc_digests(registry: &OsStr) -> Result<String, Stop> {
    let registry = load(registry)?;
    printing(|out| {
        for (tool, name) in [("java", "jdk.tar.gz"), ("jar", "tla2tools.jar")] {
            let name = Value::String(Text::from(name));
            print(out, &[members(&registry, &[tool, "sha256"])?, &name], " ")?;
        }
        Ok(())
    })
}

fn opening(value: &Value, count: usize, what: &str) -> Result<Text, Stop> {
    let text = string(value, what)?;
    Ok(Text::from_code_points(text.code_points().take(count)).expect("code points of a text"))
}

/// The name of the TLC tools' cache entry: the first 16 characters of the JDK's declared
/// SHA-256, a hyphen and the first 16 of the jar's.
///
/// # Errors
///
/// `tlc_prefix` refuses a registry without one of the two digests, and a digest that is no
/// string.
pub fn tlc_prefix(registry: &OsStr) -> Result<String, Stop> {
    let registry = load(registry)?;
    let java = opening(
        members(&registry, &["java", "sha256"])?,
        16,
        "the JDK's digest",
    )?;
    let jar = opening(
        members(&registry, &["jar", "sha256"])?,
        16,
        "the jar's digest",
    )?;
    Ok(format!("{}-{}\n", utf8(&java)?, utf8(&jar)?))
}

const QUINT_TOOLS: [&str; 4] = ["java", "node", "apalache", "quint"];

/// The architectures the lanes install Node.js on, by the name of [`std::env::consts::ARCH`], each with the
/// word that the name of its archive holds.
#[cfg(target_os = "linux")]
const NODE_ARCHIVES: [(&str, &str); 2] = [("x86_64", "-linux-x64."), ("aarch64", "-linux-arm64.")];

/// The registry at `registry` as [`hosted`] gives it for a host of the architecture `machine`. The cache
/// entry's name and the archives' lines are both read from it, so a registry that `quint_registry` refuses
/// has the lane neither take a cached tree nor fetch an archive.
///
/// # Errors
///
/// `quint_registry` refuses a registry without one whole Node.js pin for `machine`: the URL of an archive
/// named for that architecture, the archive's SHA-256 and the digest of its installed tree, all in the one
/// member that [`hosted`] takes: `node.<machine>`, or `node` itself on x86-64 where that one is absent.
#[cfg(target_os = "linux")]
pub(super) fn quint_registry(registry: &OsStr, machine: &str) -> Result<Value, Stop> {
    let mut registry = load(registry)?;
    let keys = ["node", machine];
    let own = machine != "x86_64" || members(&registry, &keys).is_ok();
    let keys = if own { &keys[..] } else { &keys[..1] };
    let text = |name: &str| {
        let pin = members(&registry, keys).ok()?;
        match members(pin, &[name]) {
            Ok(Value::String(text)) => Some(text.to_string()),
            _ => None,
        }
    };
    let url = text("url").filter(|_| text("sha256").is_some() && text("install").is_some());
    let named = NODE_ARCHIVES
        .iter()
        .find(|(own, _)| *own == machine)
        .zip(url.as_deref().and_then(|url| url.rsplit('/').next()))
        .is_some_and(|((_, word), name)| name.contains(word));
    if !named {
        return Err(Stop::refused(format!(
            "the registry holds no whole Node.js pin for this host, whose architecture is {machine}: under {}, the \
             URL of an archive named for it, the archive's SHA-256 and the digest of its installed tree",
            keys.join(".")
        )));
    }
    if let Value::Object(registry) = &mut registry {
        hosted(registry, machine);
    }
    Ok(registry)
}

/// The registry declares archives for Linux alone, so a host of another system has none to install.
#[cfg(not(target_os = "linux"))]
fn quint_registry(_registry: &OsStr, _machine: &str) -> Result<Value, Stop> {
    Err(Stop::refused(
        "the words quint-archives and quint-prefix need Linux",
    ))
}

/// One line for each archive of the Quint tools that this host installs, the JDK, Node.js, Apalache and
/// Quint in that order: the archive's file name, its declared SHA-256 and its URL.
///
/// # Errors
///
/// `quint_archives` refuses what [`quint_registry`] refuses, and a registry without a tool's digest or URL,
/// behind the lines of the tools ahead of it.
pub fn quint_archives(registry: &OsStr) -> Result<String, Stop> {
    quint_archives_of(&quint_registry(registry, std::env::consts::ARCH)?)
}

pub(super) fn quint_archives_of(registry: &Value) -> Result<String, Stop> {
    let names = ["jdk.tar.gz", "node.tar.xz", "apalache.tgz", "quint.tgz"];
    printing(|out| {
        for (tool, name) in QUINT_TOOLS.into_iter().zip(names) {
            let name = Value::String(Text::from(name));
            let digest = members(registry, &[tool, "sha256"])?;
            print(
                out,
                &[&name, digest, members(registry, &[tool, "url"])?],
                " ",
            )?;
        }
        Ok(())
    })
}

/// The directory Quint looks for Apalache in: `apalache-dist-` and the declared version.
///
/// # Errors
///
/// `quint_apalache` refuses a registry without the version, and a version that is no string.
pub fn quint_apalache(registry: &OsStr) -> Result<String, Stop> {
    let registry = load(registry)?;
    let version = members(&registry, &["apalache", "version"])?;
    let version = string(version, "Apalache's version")?;
    Ok(format!("apalache-dist-{}\n", utf8(version)?))
}

/// The name of the cache entry of the Quint tools that this host installs: the first 12 characters of each
/// archive's declared SHA-256, in the order of [`quint_archives`], and of the declared digest of Quint's
/// installed tree, joined by hyphens.
///
/// # Errors
///
/// `quint_prefix` refuses what [`quint_registry`] refuses, a registry without one of the five digests, and a
/// digest that is no string.
pub fn quint_prefix(registry: &OsStr) -> Result<String, Stop> {
    quint_prefix_of(&quint_registry(registry, std::env::consts::ARCH)?)
}

pub(super) fn quint_prefix_of(registry: &Value) -> Result<String, Stop> {
    let mut parts = Vec::new();
    for tool in QUINT_TOOLS {
        let digest = members(registry, &[tool, "sha256"])?;
        parts.push(opening(digest, 12, "an archive's digest")?);
    }
    let install = members(registry, &["quint", "install"])?;
    parts.push(opening(install, 12, "the installed tree's digest")?);
    Ok(format!("{}\n", utf8(&Text::join("-", &parts))?))
}
