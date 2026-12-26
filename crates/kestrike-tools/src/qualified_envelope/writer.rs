//! An `asan` or `qemu` run returns either an envelope built from the run's arguments, the committed
//! measurement, the install record and its bindings, or the refusal of the first check the run fails,
//! in the order [`envelope`] gives.

use std::path::Path;

use crate::json::{self, Integer, Object, Value};
use crate::python::type_name;
use crate::text::{Text, newlines, text};

use super::deadline::{deadline_gaps, factor};
use super::host::{guest_resource_gaps, host_gaps};
use super::measurement::{Basis, Domain};
use super::records::{
    archive_rows, artifact_reference, checkout_path, is_file, lineage, parent, pure, read_json,
    read_whole, recorded, reference_rows_digest, sha256,
};
use super::refusal::Refusal;

const INVENTORY: &str = "scripts/test-inventory.json";

/// The return value of [`protected_reference`] and [`UNPROTECTED_REFERENCE`] both start with
/// `REFERENCE_LINE`.
pub const REFERENCE_LINE: &str = "- artifact reference ";

pub const UNPROTECTED_REFERENCE: &str = "- artifact reference holds no archives_sha256: unprotected, an archive of its install outside native-archives.txt can change under it";

pub fn protected_reference(digest: &Text) -> Text {
    text!(
        REFERENCE_LINE,
        "archives_sha256 ",
        digest,
        ": the SHA-256 of its install's archive rows"
    )
}

/// The return value of [`measured_line`] starts with `MEASURED_LINE`.
pub const MEASURED_LINE: &str = "- measured archives_sha256 ";

pub fn measured_line(digest: &Text) -> Text {
    text!(
        MEASURED_LINE,
        digest,
        ": the SHA-256 of the install's archive rows"
    )
}

/// `measured` is the expected SHA-256 of the archive-rows file at `path`.
#[derive(Clone, Debug)]
pub struct ArchiveRows {
    pub path: Text,
    pub measured: Text,
}

/// `AsanArgs` holds each `Text` argument as supplied on the command line.
#[derive(Clone, Debug)]
pub struct AsanArgs {
    pub record: Text,
    pub bindings: Text,
    pub target: Text,
    pub rustflags: Text,
    pub sanitizer: Text,
    pub compilers: Text,
    pub configure: Text,
    pub archives: Text,
    /// With `Some(path)`, the envelope records the file's SHA-256 in `native.archives_sha256`.
    pub archive_rows: Option<ArchiveRows>,
    pub lineage: Text,
    pub runtime: Text,
    pub rustc: Text,
    pub llvm: Text,
    pub build_minutes: Integer,
    pub run_minutes: Integer,
}

/// The envelope writes the requested accelerator to `host.accel` and compares it with the measured
/// host's accelerator. The names [`name`](Self::name) returns match
/// [`ACCELERATORS`](super::ACCELERATORS).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Accel {
    Kvm,
    Tcg,
}

impl Accel {
    pub(super) const ALL: [Self; 2] = [Self::Kvm, Self::Tcg];
    pub const fn name(self) -> &'static str {
        match self {
            Self::Kvm => "kvm",
            Self::Tcg => "tcg",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|accel| accel.name() == name)
    }
}

/// `QemuArgs` holds each `Text` argument as supplied on the command line.
#[derive(Clone, Debug)]
pub struct QemuArgs {
    pub artifact: Text,
    /// If the reference contains `archives_sha256`, the envelope requires `Some(path)` and checks
    /// the file's SHA-256 against that digest.
    pub archive_rows: Option<ArchiveRows>,
    pub compilers: Text,
    pub configure: Text,
    pub lineage: Text,
    pub host_kernel: Text,
    pub host_machine: Text,
    pub runner: Text,
    pub accel: Accel,
    pub inputs: Text,
    pub executable: Text,
    pub initrd: Text,
    pub cpus: Integer,
    pub memory_mib: Integer,
    pub backing_mib: Integer,
    pub handshake_minutes: Integer,
    pub run_minutes: Integer,
}

/// The `Args` variant selects the domain whose rules `envelope` checks.
#[derive(Clone, Debug)]
pub enum Args {
    Asan(AsanArgs),
    Qemu(QemuArgs),
}

/// The run's `GITHUB_RUN_ATTEMPT` and `GITHUB_RUN_ID`, `None` where the variable is unset. The
/// envelope writes `local` for a variable that is `None` or empty.
#[derive(Clone, Debug, Default)]
pub struct Run {
    pub attempt: Option<Text>,
    pub id: Option<Text>,
}

/// `top` is the resolved checkout root, under which the install records, the generated outputs and
/// the inventory lie, and `measurement` is the path of the committed measurement. `envelope` opens
/// `measurement` and each path in `args` in pathlib's pure form, resolving a relative path from the
/// working directory.
///
/// A sentence and the `path` members of `inputs`, `executable` and `initrd` write a path of `args` as
/// given, and the sentences of the runtime and `runtime.archive` write the runtime's pure form.
/// `generated` is the pure parent of the bindings path, and `install` is the record's resolution
/// relative to `top` where it lies under `top`, else the record's path as given. For `qemu` the
/// reference's `generated` names the record under the top's installs directory, and the record's
/// `Output` line names the bindings. An absolute `Output` path selects the bindings directly; a relative
/// `Output` path starts at the outputs directory, and a `..` component can lead outside `top`.
///
/// # Errors
///
/// `envelope` returns the sentence of the first check the run fails, or the fault of the check at
/// which an input prevents evaluation. The order for `asan`: the measurement, the runtime archive, the
/// lineage, the record's and the bindings' lines, the target, the resolution of the
/// record's path, the deadlines, the runtime's digest. For `qemu`: the measurement, the artifact
/// reference, the lineage, the record's and the bindings' lines, the target, the
/// resolution of the record's path, the
/// deadlines, the host and then the guest settings, and the digests of the inputs file, the executable
/// and the initrd. A `qemu` run whose run minutes are a positive integer reads the inventory, and a
/// fault of the deadline rule stands in place of the deadline gaps found ahead of it.
pub fn envelope(args: &Args, top: &Path, run: &Run, measurement: &Text) -> Result<Value, Refusal> {
    let (domain, rows) = match args {
        Args::Asan(args) => (Domain::Asan, &args.archive_rows),
        Args::Qemu(args) => (Domain::Qemu, &args.archive_rows),
    };
    let rows = rows
        .as_ref()
        .map(|rows| archive_rows(&rows.path, &rows.measured))
        .transpose()?;
    let value = read_json(measurement, "measurement")?;
    let basis = Basis::at(&value, domain, measurement)?;
    let mut written = match args {
        Args::Asan(args) => asan_envelope(args, rows, top, run, &basis)?,
        Args::Qemu(args) => qemu_envelope(args, rows, top, run, &basis, &value)?,
    };
    written.insert("measured", value);
    Ok(Value::Object(written))
}

/// `envelope_text` matches `json.dumps(envelope, indent=2, sort_keys=True)`. Its output ends at the
/// final JSON token, and it renders a non-finite float as `NaN`, `Infinity` or `-Infinity`.
/// A reservation failure reaches the caller before it writes any part of the envelope.
pub fn envelope_text(envelope: &Value) -> Result<String, json::Unfit> {
    json::try_indented_by_nonfinite(envelope, 2)
}

/// Each domain supplies `Shared` from its run's arguments.
struct Shared<'a> {
    record: &'a Text,
    bindings: &'a Text,
    target: &'a Text,
    rustflags: &'a Text,
    native: Object,
    minutes: [&'a Integer; 2],
}

fn string(text: &Text) -> Value {
    Value::String(text.clone())
}

fn record(members: impl IntoIterator<Item = (&'static str, Value)>) -> Object {
    let mut record = Object::new();
    for (name, value) in members {
        record.insert(name, value);
    }
    record
}

fn native(
    compilers: &Text,
    configure: &Text,
    archives: &Text,
    rows: Option<Text>,
    lineage: Text,
) -> Object {
    let mut native = record([
        ("compilers", string(compilers)),
        ("configure", string(configure)),
        ("archives", string(archives)),
        ("lineage", Value::String(lineage)),
    ]);
    if let Some(rows) = rows {
        native.insert("archives_sha256", Value::String(rows));
    }
    native
}

/// `bound_rows` checks the reference's `archives_sha256` against the SHA-256 of the archive-rows
/// file at `rows` and returns the shared digest. It returns `None` for a reference that holds no
/// `archives_sha256`.
///
/// # Errors
///
/// If the reference contains `archives_sha256`, `bound_rows` requires `Some(path)` and a matching
/// file digest.
fn bound_rows(
    named: Option<&Text>,
    reference: &Text,
    rows: Option<(&Text, Text)>,
) -> Result<Option<Text>, Refusal> {
    let Some(named) = named else {
        return Ok(None);
    };
    let Some((rows, digest)) = rows else {
        return Err(Refusal::Sentence(text!(
            "the artifact reference ",
            reference,
            " holds archives_sha256, and the run names no archive rows to read it against"
        )));
    };
    if digest != *named {
        return Err(Refusal::Sentence(text!(
            "the artifact's archives_sha256 ",
            named,
            " differs from ",
            digest,
            ", the SHA-256 of the archive rows in ",
            rows
        )));
    }
    Ok(Some(digest))
}

/// `reference_rows` returns the `archives_sha256` of the artifact reference at `reference` once it
/// equals the SHA-256 of the archive-rows file at `rows`, and `None` for a reference that holds no
/// `archives_sha256`.
pub fn reference_rows(reference: &Text, rows: &ArchiveRows) -> Result<Option<Text>, Refusal> {
    let digest = archive_rows(&rows.path, &rows.measured)?;
    let named = reference_rows_digest(reference)?;
    bound_rows(named.as_ref(), reference, Some((&rows.path, digest)))
}

pub fn measured_rows(rows: &ArchiveRows) -> Result<Text, Refusal> {
    archive_rows(&rows.path, &rows.measured).map(|digest| measured_line(&digest))
}

fn named(variable: Option<&Text>) -> Value {
    match variable {
        Some(value) if !value.is_empty() => string(value),
        _ => Value::String(Text::from("local")),
    }
}

/// `core` returns the members both domains write, with a null `measured` member that [`envelope`]
/// replaces by the measurement.
fn core(shared: Shared<'_>, top: &Path, run: &Run, basis: &Basis<'_>) -> Result<Object, Refusal> {
    let found = recorded(shared.record, shared.bindings)?;
    if found.target != *shared.target {
        return Err(Refusal::Sentence(text!(
            shared.record,
            " records another target than ",
            shared.target
        )));
    }
    let install = checkout_path(shared.record, top)?;
    let generated = parent(shared.bindings);
    let deadlines = deadlines(basis, shared.minutes, top)?;
    Ok(record([
        ("domain", Value::String(Text::from(basis.domain().name()))),
        ("attempt", named(run.attempt.as_ref())),
        ("run", named(run.id.as_ref())),
        ("target", string(shared.target)),
        ("rustflags", string(shared.rustflags)),
        ("install", Value::String(install)),
        ("generated", Value::String(generated)),
        ("header_digest", Value::String(found.header_digest)),
        ("generator_digest", Value::String(found.generator_digest)),
        ("generator", Value::String(found.generator)),
        ("native", Value::Object(shared.native)),
        ("deadlines", deadlines),
        ("measured", Value::Null),
    ]))
}

/// `deadlines` pairs `minutes` with the deadline names in the domain's order and looks up each name
/// in [`super::FACTORS`]. If [`deadline_gaps`] reports gaps, `deadlines` returns the first as
/// `Refusal::Sentence`.
fn deadlines(basis: &Basis<'_>, minutes: [&Integer; 2], top: &Path) -> Result<Value, Refusal> {
    let mut written = Object::new();
    for (name, minutes) in basis.domain().deadlines().into_iter().zip(minutes) {
        let factor = factor(name);
        written.insert(format!("{name}_minutes"), Value::Integer(minutes.clone()));
        written.insert(
            format!("{name}_factor"),
            Value::Integer(Integer::from(u64::from(factor))),
        );
    }
    let written = Value::Object(written);
    let gaps = deadline_gaps(basis, &written, || inventory(top))?;
    match gaps.into_iter().next() {
        Some(gap) => Err(Refusal::Sentence(gap)),
        None => Ok(written),
    }
}

/// `inventory` returns the `qemu` member of the inventory under `top`. It reports a failed read,
/// invalid UTF-8, malformed JSON, insufficient memory for the parsed value, a non-object root and a
/// missing `qemu` member.
fn inventory(top: &Path) -> Result<Value, Text> {
    let read = read_whole(&top.join(INVENTORY))
        .map_err(|error| text!(INVENTORY, " under the top is unread: ", error.to_string()))?;
    let decoded =
        String::from_utf8(read).map_err(|_| text!(INVENTORY, " holds bytes that are no UTF-8"))?;
    let parsed = json::try_parse(&newlines(decoded))
        .map_err(|unfit| text!(INVENTORY, " is unparsed: ", unfit.to_string()))?;
    match parsed {
        Ok(Value::Object(mut document)) => document
            .remove("qemu")
            .ok_or_else(|| text!(INVENTORY, " holds no qemu member")),
        Ok(other) => Err(text!(
            INVENTORY,
            " holds ",
            type_name(&other),
            ", where a record is required"
        )),
        Err(error) => Err(text!(INVENTORY, " is no JSON: ", error.to_string())),
    }
}

fn asan_envelope(
    args: &AsanArgs,
    rows: Option<Text>,
    top: &Path,
    run: &Run,
    basis: &Basis<'_>,
) -> Result<Object, Refusal> {
    let runtime = pure(&args.runtime);
    if !is_file(&runtime)? {
        return Err(Refusal::Sentence(text!(
            "the sanitizer runtime ",
            runtime,
            " is missing"
        )));
    }
    let identity = lineage(&args.record, &args.lineage)?;
    let shared = Shared {
        record: &args.record,
        bindings: &args.bindings,
        target: &args.target,
        rustflags: &args.rustflags,
        native: native(
            &args.compilers,
            &args.configure,
            &args.archives,
            rows,
            identity,
        ),
        minutes: [&args.build_minutes, &args.run_minutes],
    };
    let mut envelope = core(shared, top, run, basis)?;
    envelope.insert("sanitizer", string(&args.sanitizer));
    let digest = sha256(&runtime)?;
    envelope.insert(
        "runtime",
        Value::Object(record([
            ("archive", Value::String(runtime)),
            ("sha256", Value::String(digest)),
            ("rustc", string(&args.rustc)),
            ("llvm", string(&args.llvm)),
        ])),
    );
    Ok(envelope)
}

fn qemu_envelope(
    args: &QemuArgs,
    rows: Option<Text>,
    top: &Path,
    run: &Run,
    basis: &Basis<'_>,
    measured: &Value,
) -> Result<Object, Refusal> {
    let artifact = artifact_reference(&args.artifact, top)?;
    let identity = lineage(artifact.record(), &args.lineage)?;
    let rows = bound_rows(
        artifact.archive_rows_digest(),
        &args.artifact,
        args.archive_rows.as_ref().map(|rows| &rows.path).zip(rows),
    )?;
    let shared = Shared {
        record: artifact.record(),
        bindings: artifact.bindings(),
        target: artifact.member("target"),
        rustflags: artifact.member("rustflags"),
        native: native(
            &args.compilers,
            &args.configure,
            artifact.member("archives"),
            rows,
            identity,
        ),
        minutes: [&args.handshake_minutes, &args.run_minutes],
    };
    let mut envelope = core(shared, top, run, basis)?;
    envelope.insert("artifact", Value::Object(artifact.into_reference()));
    let host = record([
        ("kernel", string(&args.host_kernel)),
        ("machine", string(&args.host_machine)),
        ("runner", string(&args.runner)),
        ("accel", Value::String(Text::from(args.accel.name()))),
    ]);
    let guest = Value::Object(record([
        ("cpus", Value::Integer(args.cpus.clone())),
        ("memory_mib", Value::Integer(args.memory_mib.clone())),
        ("backing_mib", Value::Integer(args.backing_mib.clone())),
    ]));
    let mut gaps = host_gaps(basis, &host)?;
    gaps.extend(guest_resource_gaps(measured, &guest));
    if let Some(gap) = gaps.into_iter().next() {
        return Err(Refusal::Sentence(gap));
    }
    envelope.insert("host", Value::Object(host));
    envelope.insert("guest", guest);
    for (name, path) in [
        ("inputs", &args.inputs),
        ("executable", &args.executable),
        ("initrd", &args.initrd),
    ] {
        let digest = sha256(path)?;
        envelope.insert(
            name,
            Value::Object(record([
                ("path", string(path)),
                ("sha256", Value::String(digest)),
            ])),
        );
    }
    Ok(envelope)
}

#[cfg(test)]
#[path = "writer_tests.rs"]
mod tests;
