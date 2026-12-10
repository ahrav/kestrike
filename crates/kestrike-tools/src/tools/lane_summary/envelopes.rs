//! The summaries of the two lanes that run under a qualified envelope: the address-sanitized
//! library tests and the guest binder in a QEMU guest. Each prints the selection's counts and
//! then the envelope's and the guest's records, a member they lack as `None`.

use super::report::{Summary, line};
use super::suites::{count, modules_of, true_member, within};
use super::values::{Number, holds, members_of, shown, sorted_items, sum};
use crate::json::{Integer, Value};
use crate::python::{self, truthy, type_name};
use crate::text::{Text, text};
use crate::tools::json_field::document::{Stop, get, iterate, members};

/// `outer.get(key) or {}`, where an absent `outer` is an empty object: the member where it is
/// true.
fn inner<'v>(outer: Option<&'v Value>, key: &str) -> Result<Option<&'v Value>, Stop> {
    match outer {
        Some(outer) => true_member(outer, key),
        None => Ok(None),
    }
}

/// The names of `value`'s items, each in backquotes, with `, ` between each two.
fn quoted(value: &Value, what: &str) -> Result<Text, Stop> {
    let items = iterate(value, what)?;
    let names: Vec<Text> = items
        .iter()
        .map(|name| text!("`", shown(Some(name)), "`"))
        .collect();
    Ok(Text::join(", ", &names))
}

fn or_none(text: Text) -> Text {
    if text.is_empty() {
        Text::from("none")
    } else {
        text
    }
}

/// The deadline line's ending, which both lanes share: the measured peak, the CPUs, the memory
/// and the date of the measurement.
fn measured_under(measured: Option<&Value>) -> Result<Text, Stop> {
    let peak = within(measured, "peak_rss_mib")?;
    let (cpus, memory) = (within(measured, "cpus")?, within(measured, "memory_mib")?);
    let date = within(measured, "date")?;
    let under = text!(" MiB under ", cpus, " CPUs and ", memory, " MiB on ", date);
    Ok(text!("measured peak ", peak, under))
}

pub(super) fn asan(summary: &Summary<'_>, targets: &Value, out: &mut String) -> Result<(), Stop> {
    let envelope = summary.load("qualified.json")?.filter(truthy);
    let envelope = envelope.as_ref();
    for (target, counts) in sorted_items(targets, "the targets")? {
        let witnesses = get(counts, "witnesses")?;
        let modules = match inner(witnesses, "executed_modules")? {
            Some(modules) => modules_of(modules)?,
            None => Text::new(),
        };
        let controls = match witnesses {
            Some(witnesses) => get(witnesses, "controls")?,
            None => None,
        };
        let controls = match controls {
            Some(controls) => quoted(controls, "the controls")?,
            None => Text::new(),
        };
        let executed = text!(count(Some(counts), "executed")?, " executed, ");
        let ignored = text!(count(Some(counts), "observed_ignored")?, " ignored; ");
        let attributed = text!("; attributed per module: ", or_none(modules));
        line(
            out,
            &text!(
                "- ",
                target,
                ": ",
                executed,
                ignored,
                "controls ",
                or_none(controls),
                attributed
            ),
        )?;
    }
    let (attempt, target) = (within(envelope, "attempt")?, within(envelope, "target")?);
    let sanitizer = within(envelope, "sanitizer")?;
    let flags = text!("; rustflags `", within(envelope, "rustflags")?, "`");
    let built = text!(
        "- attempt ",
        attempt,
        "; target ",
        target,
        "; sanitizer ",
        sanitizer
    );
    line(out, &text!(built, flags))?;
    let generated = within(envelope, "generated")?;
    let (header, generator) = (
        within(envelope, "header_digest")?,
        within(envelope, "generator_digest")?,
    );
    let by = text!("; generator ", within(envelope, "generator")?);
    let digests = text!("; header digest ", header, "; generator digest ", generator);
    line(out, &text!("- generated ", generated, digests, by))?;
    let native = inner(envelope, "native")?;
    let runtime = inner(envelope, "runtime")?;
    let (compilers, configure) = (within(native, "compilers")?, within(native, "configure")?);
    let archives = text!("; archives ", within(native, "archives")?);
    line(
        out,
        &text!(
            "- native compilers ",
            compilers,
            "; configure ",
            configure,
            archives
        ),
    )?;
    let (archive, digest) = (within(runtime, "archive")?, within(runtime, "sha256")?);
    let (rustc, llvm) = (within(runtime, "rustc")?, within(runtime, "llvm")?);
    let named = text!("- sanitizer runtime ", archive, " sha256 ", digest);
    line(out, &text!(named, "; ", rustc, "; LLVM ", llvm))?;
    let deadlines = inner(envelope, "deadlines")?;
    let measured = inner(envelope, "measured")?;
    let build = text!(
        "build ",
        within(deadlines, "build_minutes")?,
        "m, at least ",
        within(deadlines, "build_factor")?,
        " times the measured ",
        within(measured, "build_seconds")?,
        " s; "
    );
    let run = text!(
        "run ",
        within(deadlines, "run_minutes")?,
        "m, at least ",
        within(deadlines, "run_factor")?,
        " times the measured ",
        within(measured, "run_seconds")?,
        " s; "
    );
    line(
        out,
        &text!("- deadlines: ", build, run, measured_under(measured)?),
    )?;
    line(
        out,
        &Text::from(
            "- leak detection off; covers the sanitized Rust and native code of both library test \
             binaries on this host alone",
        ),
    )?;
    summary.pins(out)
}

pub(super) fn qemu(
    summary: &Summary<'_>,
    inventory: &Value,
    targets: &Value,
    out: &mut String,
) -> Result<(), Stop> {
    let envelope = summary.load("qualified.json")?.filter(truthy);
    let guest = summary.load("guest.json")?.filter(truthy);
    let (envelope, guest) = (envelope.as_ref(), guest.as_ref());
    let declared = members(inventory, &["qemu"])?;
    let target = members(declared, &["target"])?;
    let listed = members_of(targets, "the targets")?;
    let counts = match target {
        Value::String(name) => listed.get_text(name),
        Value::Array(_) | Value::Object(_) => {
            return Err(Stop::refused(format!(
                "a {} names no target",
                type_name(target)
            )));
        }
        _ => None,
    };
    let tests = members(declared, &["tests"])?;
    let selected = python::len(tests)
        .ok_or_else(|| Stop::refused(format!("a {} of tests has no length", type_name(tests))))?;
    let executed = text!(count(counts, "executed")?, " of ", selected);
    let place = text!(
        " guest cases executed by exact ID among the ignored cases of ",
        shown(Some(target))
    );
    let filtered = text!(", ", count(counts, "filtered")?, " filtered out; ");
    line(
        out,
        &text!("- ", executed, place, filtered, quoted(tests, "the tests")?),
    )?;
    let outcome = text!(
        "- guest outcome ",
        within(guest, "outcome")?,
        "; reports ",
        within(guest, "reports")?,
        "; ready ",
        within(guest, "ready")?
    );
    let exits = text!(
        "; guest exit ",
        within(guest, "guest_exit")?,
        ", QEMU exit ",
        within(guest, "qemu_exit")?,
        " in ",
        within(guest, "seconds")?,
        " s"
    );
    line(out, &text!(outcome, exits))?;
    let identity = inner(guest, "identity")?;
    let volume = text!("volume ", within(identity, "volume")?);
    let instance = text!(", instance ", within(identity, "instance")?);
    let model = text!(
        ", model ",
        within(identity, "model")?,
        ", pci ",
        within(identity, "pci")?
    );
    let version = text!("; ", within(guest, "qemu_version")?);
    line(
        out,
        &text!("- identity: ", volume, instance, model, version),
    )?;
    let inputs = inner(guest, "inputs")?;
    let mut digests = Vec::new();
    for name in ["qemu", "kernel", "initrd"] {
        digests.push(text!(name, " ", within(inner(inputs, name)?, "sha256")?));
    }
    line(out, &text!("- inputs: ", Text::join("; ", &digests)))?;
    let bounds = inner(guest, "bounds")?;
    let (backing, cleanup) = (inner(guest, "backing")?, inner(guest, "cleanup")?);
    let mut iommu = Vec::new();
    if let Some(argv) = inner(guest, "argv")? {
        for word in iterate(argv, "the guest's argv")?.iter() {
            if holds(word, "iommu")? {
                iommu.push(word.clone());
            }
        }
    }
    let settings = if iommu.is_empty() {
        Text::from("absent")
    } else {
        shown(Some(&Value::Array(iommu)))
    };
    let bounds = bounds.map_or_else(|| Text::from("{}"), |bounds| shown(Some(bounds)));
    let held = text!("; backing ", within(backing, "bytes")?, " bytes, removed ");
    let removed = within(cleanup, "backing_removed")?;
    line(
        out,
        &text!(
            "- bounds ",
            bounds,
            held,
            removed,
            "; IOMMU settings ",
            settings
        ),
    )?;
    let (artifact, host) = (inner(envelope, "artifact")?, inner(envelope, "host")?);
    let built = text!(
        "- attempt ",
        within(envelope, "attempt")?,
        "; artifact ",
        within(artifact, "generated")?,
        " target ",
        within(artifact, "target")?,
        " header digest ",
        within(artifact, "header_digest")?
    );
    let from = text!(
        " generator digest ",
        within(artifact, "generator_digest")?,
        " archives ",
        within(artifact, "archives")?,
        " install ",
        within(artifact, "install")?,
        " from ",
        within(artifact, "source")?
    );
    line(out, &text!(built, from))?;
    let on = text!(
        "- host ",
        within(host, "kernel")?,
        " ",
        within(host, "machine")?
    );
    let accel = text!(" accel ", within(host, "accel")?);
    let file = within(inner(envelope, "inputs")?, "sha256")?;
    line(out, &text!(on, accel, "; inputs file ", file))?;
    let deadlines = inner(envelope, "deadlines")?;
    let measured = inner(envelope, "measured")?;
    let zero = Value::Integer(Integer::from(0u64));
    let mut seconds = Vec::new();
    if let Some(cases) = get(declared, "namespace_cases")? {
        for case in iterate(cases, "the namespace cases")?.iter() {
            let deadline = Number::of(members(case, &["deadline_seconds"])?, "a case's deadline")?;
            let drain = get(declared, "member_drain_seconds")?.unwrap_or(&zero);
            seconds.push(
                deadline
                    .plus(&Number::of(drain, "the members' drain")?)?
                    .value(),
            );
        }
    }
    let members_seconds = shown(Some(&sum(&seconds)?.value()));
    let handshake = text!(
        "handshake ",
        within(deadlines, "handshake_minutes")?,
        "m, at least ",
        within(deadlines, "handshake_factor")?,
        " times the measured ",
        within(measured, "handshake_seconds")?,
        " s; "
    );
    let run = text!(
        "run ",
        within(deadlines, "run_minutes")?,
        "m, at least ",
        within(deadlines, "run_factor")?,
        " times the measured ",
        within(measured, "run_seconds")?,
        " s plus the namespace members' ",
        members_seconds,
        " s; "
    );
    line(
        out,
        &text!("- deadlines: ", handshake, run, measured_under(measured)?),
    )?;
    line(
        out,
        &Text::from(
            "- covers the binder over the guest's emulated controller behind its IOMMU; physical \
             DMA and containment stay with the hardware lanes",
        ),
    )?;
    summary.pins(out)
}
