//! An enveloped domain's receipt carries the envelope its lane wrote (`qualified`) and, for the
//! guest lane, the harness's run record (`guest`). [`qualification_gaps`] returns the refusals
//! such a receipt earns: `unqualified` for each gap of the envelope and of the guest record, and
//! `missing-result` for each required control with no `ok` outcome. [`console_gaps`] holds the
//! guest record to the lane's logged console.
//!
//! A sentence writes a quoted value by [`python::repr_3_9`] and a bare one by [`said`], and a
//! rule reads a member's truth by [`python::truthy`] and compares two values by
//! [`python::equal`].

use std::borrow::Cow;
use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs::Metadata;
use std::io;
use std::path::{Path, PathBuf};

use super::evidence::{named, read_once};
use super::fault::Fault;
use super::shared::{READ_LIMIT, dict_of, spelled};
use super::values::{key, member, members, said};
use crate::guest_binder::{
    self, CONSOLE_BYTES, CONSOLE_LINES, REPORT_BOUND, console_entries, console_exit, console_lines,
    console_ready, console_reports, console_summary, namespace_gaps, ordered, over_lines,
    overflowed, passing_summary,
};
use crate::json::{Integer, Object, Text, Value};
use crate::measure::sha256::is_hex;
use crate::qualified_envelope::{
    self, Basis, Domain, MEASURED_LINE, REFERENCE_LINE, UNPROTECTED_REFERENCE, deadline_gaps,
    guest_resource_gaps, host_gaps, measured_line, protected_reference,
};
use crate::text::{newlines, text};
use crate::{paths, python};

/// What a field of an envelope must hold beyond a Python-truthy value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Admissible {
    Filled,
    Exactly(&'static str),
    /// A record in which each of these members is Python-truthy.
    Record(&'static [&'static str]),
}

/// The fields of every enveloped domain's envelope, in the order a sentence lists them.
const ENVELOPE: [(&str, Admissible); 10] = [
    ("target", Admissible::Filled),
    ("rustflags", Admissible::Filled),
    ("install", Admissible::Filled),
    ("generated", Admissible::Filled),
    ("header_digest", Admissible::Filled),
    ("generator_digest", Admissible::Filled),
    ("generator", Admissible::Filled),
    (
        "native",
        Admissible::Record(&["compilers", "configure", "archives", "lineage"]),
    ),
    ("deadlines", Admissible::Filled),
    ("measured", Admissible::Filled),
];

/// The fields the sanitized lane's envelope adds behind [`ENVELOPE`].
const ASAN: [(&str, Admissible); 2] = [
    ("sanitizer", Admissible::Exactly("address")),
    (
        "runtime",
        Admissible::Record(&["archive", "sha256", "rustc", "llvm"]),
    ),
];

/// The fields the guest lane's envelope adds behind [`ENVELOPE`].
const QEMU: [(&str, Admissible); 5] = [
    (
        "artifact",
        Admissible::Record(&[
            "target",
            "rustflags",
            "generated",
            "header_digest",
            "generator_digest",
            "archives",
            "install",
            "source",
        ]),
    ),
    (
        "host",
        Admissible::Record(&["kernel", "machine", "runner", "accel"]),
    ),
    ("inputs", Admissible::Record(&["path", "sha256"])),
    ("executable", Admissible::Record(&["path", "sha256"])),
    ("initrd", Admissible::Record(&["path", "sha256"])),
];

/// The harness's name for the outcome of a guest run that passed.
const GUEST_PASS: &str = "qualified pass";

/// The fields an envelope's credit reads: the names of [`ENVELOPE`], each enveloped domain with
/// the names it adds behind them, and the members of the guest lane's `artifact` record.
pub type Enveloped = (
    Vec<&'static str>,
    Vec<(&'static str, Vec<&'static str>)>,
    &'static [&'static str],
);

/// `enveloped_fields` returns the [`Enveloped`] fields of [`ENVELOPE`], [`ASAN`] and [`QEMU`].
pub fn enveloped_fields() -> Enveloped {
    let names = |fields: &[(&'static str, Admissible)]| -> Vec<&'static str> {
        fields.iter().map(|(name, _)| *name).collect()
    };
    let artifact = match QEMU[0] {
        ("artifact", Admissible::Record(members)) => members,
        _ => &[],
    };
    (
        names(&ENVELOPE),
        vec![("asan", names(&ASAN)), ("qemu", names(&QEMU))],
        artifact,
    )
}

/// The directory of the committed install records, below the top level.
const INSTALLS: &str = "crates/spdk-sys/src/generated/installs";

/// [`record_name`] rejects an `install` of more than `PATH_MAX` bytes ahead of every file-system
/// lookup.
const INSTALL_BYTES: usize = libc::PATH_MAX as usize;

/// [`record_name`] rejects an entry name of more than `NAME_MAX` bytes ahead of every file-system
/// lookup.
const ENTRY_BYTES: usize = libc::NAME_MAX as usize;

/// A line of an install record that starts with one of these states the lineage of the controlled
/// native build.
const LINEAGE_LINES: [&str; 2] = ["Source: ", "Patches: "];

/// Each matching line measures a single build.
const MEASUREMENT_LINES: [&str; 4] = ["Build inputs: ", "Compilers: ", "Configure: ", "Archive: "];

/// A lane's receipt binds the SHA-256 of its archive rows file under this key in `inputs`.
pub(super) const ARCHIVE_ROWS: &str = "native-archive-rows.txt";

const UNPROTECTED: &str = "the envelope holds no native.archives_sha256: unprotected, an archive of its install outside native-archives.txt can change under it";

pub(super) fn get<'a>(members: &'a Object, name: &str) -> &'a Value {
    members.get(name).unwrap_or(&Value::Null)
}

pub(super) fn filled(members: &Object, name: &str) -> bool {
    members.get(name).is_some_and(python::truthy)
}

pub(super) fn shown(value: &Value) -> String {
    python::repr_3_9(value)
}

fn names<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    shown(&Value::Array(
        names
            .into_iter()
            .map(|name| Value::String(Text::from(name)))
            .collect(),
    ))
}

fn not_iterable(value: &Value) -> Fault {
    Fault::new(
        "TypeError",
        format!("'{}' object is not iterable", python::type_name(value)),
    )
}

/// `iterated` is the members Python's iteration over `value` gives: an array's items, an
/// object's names or a text's code points.
///
/// # Errors
///
/// `iterated` returns a `TypeError` fault for a number, a boolean and null.
pub(super) fn iterated(value: &Value) -> Result<Cow<'_, [Value]>, Fault> {
    python::iterated(value).ok_or_else(|| not_iterable(value))
}

/// `run_of` is the record under `ci` of `receipt`, or an empty record for a `ci` that is absent
/// or Python-falsy.
///
/// # Errors
///
/// `run_of` returns an `AttributeError` fault for any other `ci` that is no object.
fn run_of(receipt: &Object) -> Result<Cow<'_, Object>, Fault> {
    match receipt.get("ci") {
        Some(ci) if python::truthy(ci) => members(ci).map(Cow::Borrowed),
        _ => Ok(Cow::Owned(Object::new())),
    }
}

/// The names a receipt lists under `executed`, as the set Python builds of them.
pub(super) struct Executed {
    texts: HashSet<Text>,
    others: Vec<Value>,
}

impl Executed {
    /// `of` holds each member of `receipt.executed` once; a receipt with no `executed` holds
    /// none.
    ///
    /// # Errors
    ///
    /// `of` returns a `TypeError` fault for an `executed` that Python cannot iterate, and for a
    /// member that is an array or an object, which cannot be a member of a set.
    pub(super) fn of(receipt: &Object) -> Result<Self, Fault> {
        let mut executed = Self {
            texts: HashSet::new(),
            others: Vec::new(),
        };
        let Some(listed) = receipt.get("executed") else {
            return Ok(executed);
        };
        for name in iterated(listed)?.iter() {
            match key(name)? {
                Value::String(text) => {
                    executed.texts.insert(text.clone());
                }
                other => executed.others.push(other.clone()),
            }
        }
        Ok(executed)
    }

    /// `lacks` holds where no member equals `test` by [`python::same`].
    ///
    /// # Errors
    ///
    /// `lacks` returns a `TypeError` fault for a `test` that is an array or an object.
    pub(super) fn lacks(&self, test: &Value) -> Result<bool, Fault> {
        Ok(match key(test)? {
            Value::String(text) => !self.texts.contains(text),
            other => !self.others.iter().any(|held| python::same(held, other)),
        })
    }
}

/// `namespace_ids` returns the ids of the inventory's `qemu.namespace_cases` in their order. A
/// guest run's reports hold one witness for each id.
///
/// # Errors
///
/// `namespace_ids` returns an `AttributeError` fault for an inventory that is no object, a
/// `KeyError` fault for an absent `qemu`, `namespace_cases` or `id`, and a `TypeError` fault for
/// one of another kind than [`guest_binder::namespace_ids`] takes.
pub fn namespace_ids(inventory: &Value) -> Result<Vec<Text>, Fault> {
    guest_binder::namespace_ids(members(inventory)?.get("qemu")).map_err(|fault| {
        let class = match fault.found() {
            "absent" => "KeyError",
            _ => "TypeError",
        };
        Fault::new(class, fault.to_string())
    })
}

/// `required_controls` returns the tests a run of `domain` must execute with an `ok` outcome,
/// each list with the target it stands under, in the order of the targets' names: for
/// `asan`, the `tests` of each target under the inventory's `asan.required`, and for `qemu` the
/// inventory's `qemu.tests` under its `qemu.target`.
///
/// # Errors
///
/// `required_controls` returns a fault for an inventory that lacks one of those members or holds
/// one of another kind, and for a `qemu.target` that is an array or an object.
pub fn required_controls(domain: Domain, inventory: &Value) -> Result<Vec<(Text, &Value)>, Fault> {
    match domain {
        Domain::Asan => {
            let required = members(member(member(inventory, "asan")?, "required")?)?;
            let mut controls = required
                .iter()
                .map(|(target, witnesses)| Ok((target.clone(), member(witnesses, "tests")?)))
                .collect::<Result<Vec<_>, Fault>>()?;
            controls.sort_by(|(left, _), (right, _)| left.cmp(right));
            Ok(controls)
        }
        Domain::Qemu => {
            let qemu = member(inventory, "qemu")?;
            let target = key(member(qemu, "target")?)?;
            Ok(vec![(said(target), member(qemu, "tests")?)])
        }
    }
}

fn rule_fault(fault: &qualified_envelope::Fault) -> Fault {
    let class = match fault {
        qualified_envelope::Fault::Inventory(_)
        | qualified_envelope::Fault::Shape { found: None, .. } => "KeyError",
        qualified_envelope::Fault::Shape { .. } => "TypeError",
        qualified_envelope::Fault::Unbounded { .. } => "OverflowError",
    };
    Fault::new(class, fault.to_string())
}

/// `basis_gaps` returns why the envelope's measurement and deadlines fail the rules its writer
/// applies. `missing` names the envelope's unfilled fields: an unfilled `measured` gives no gap
/// here, and an unfilled `deadlines` leaves the deadline rule out. A measurement with a gap of
/// its own gives those gaps alone. The guest lane's measurement must also be of the envelope's
/// `host`, and the envelope's `guest` settings must equal the measured ones. The guest lane's
/// run deadline reads the `qemu` entry of `inventory`.
///
/// # Errors
///
/// `basis_gaps` returns a `KeyError` fault for an inventory with no `qemu` entry where the
/// deadline rule asks for it, and the fault of a rule of [`qualified_envelope`] under the class
/// Python gives the same shape: `KeyError` for an absent member, `TypeError` for one of another
/// kind, and `OverflowError` for a least bound that overflows a double.
pub fn basis_gaps(
    domain: Domain,
    envelope: &Object,
    missing: &[&str],
    inventory: &Value,
) -> Result<Vec<Text>, Fault> {
    if missing.contains(&"measured") {
        return Ok(Vec::new());
    }
    let measured = get(envelope, "measured");
    let basis = match Basis::new(measured, domain) {
        Ok(basis) => basis,
        Err(gaps) => return Ok(gaps),
    };
    let mut gaps = Vec::new();
    if domain == Domain::Qemu {
        let host = dict_of(get(envelope, "host"));
        gaps.extend(host_gaps(&basis, &host).map_err(|fault| rule_fault(&fault))?);
        gaps.extend(guest_resource_gaps(measured, get(envelope, "guest")));
    }
    if missing.contains(&"deadlines") {
        return Ok(gaps);
    }
    let entry = || match inventory {
        Value::Object(inventory) => inventory
            .get("qemu")
            .cloned()
            .ok_or_else(|| Text::from("the inventory holds no qemu entry")),
        other => Err(text!("the inventory is a ", *python::type_name(other))),
    };
    let deadlines = deadline_gaps(&basis, get(envelope, "deadlines"), entry);
    gaps.extend(deadlines.map_err(|fault| rule_fault(&fault))?);
    Ok(gaps)
}

/// `lineage_gaps` returns why the envelope's `native.lineage` is not the identity of the
/// committed install record the envelope's `install` names: the SHA-256 of the record's bytes
/// where a line of the record starts with one of [`LINEAGE_LINES`], and `unrecorded` where none
/// does. An envelope with no `native.lineage`, or a null one, gives no gap.
///
/// The record's name below the top level is [`INSTALLS`] and one entry's name. A relative
/// `install` is that name. An absolute `install` is that name behind the resolved `top`, or
/// behind the working directory joined to `top` as the caller spells `top`. Before any
/// file-system lookup, [`record_name`] checks the [`INSTALL_BYTES`] limit and requires the suffix
/// [`INSTALLS`] followed by a single entry name. After validating the prefix, `lineage_gaps`
/// resolves the record's name against the resolved `top`. The record must resolve to a regular
/// file directly under [`INSTALLS`] of the resolved `top`, and that [`INSTALLS`] directory must
/// resolve to itself. These checks confine accepted records to the checkout's [`INSTALLS`]
/// directory. The read opens each component of the record's name with `O_NOFOLLOW`, from the
/// resolved `top`. The record is read once: the lines and the digest are of the same bytes.
///
/// The caller keeps every other writer out of the tree of `top` during the call. The read holds
/// each directory of the record's name open, and a directory that a writer renames during the
/// read keeps resolving its entries at its new place.
///
/// # Errors
///
/// `lineage_gaps` returns a `ValueError` fault for an `install` whose text holds a NUL or cannot
/// be encoded as a path, a system fault where `top`, the directory or the record cannot be
/// resolved, the fault of `read_once` for the record, which names a symbolic link at a component
/// of the spelled name, and a `UnicodeDecodeError` fault for a record that is no UTF-8.
pub fn lineage_gaps(envelope: &Object, top: &Path) -> Result<Vec<Text>, Fault> {
    lineage_gaps_with(envelope, top, &Calls::REAL)
}

/// Tests can supply `Calls` to control working-directory lookup, record status, and the step
/// before the read.
pub(super) struct Calls<'a> {
    /// `lineage_gaps_with` calls `here` once when anchoring a relative `top`.
    pub(super) here: fn() -> io::Result<PathBuf>,
    /// `lineage_gaps_with` calls `status` on the record's name below the resolved `top`.
    pub(super) status: fn(&Path) -> io::Result<Metadata>,
    /// `lineage_gaps_with` calls `step` once, between the checks of the record by name and the
    /// read.
    pub(super) step: &'a dyn Fn(),
}

impl Calls<'_> {
    pub(super) const REAL: Self = Self {
        here: std::env::current_dir,
        status: |entry| std::fs::metadata(entry),
        step: &|| {},
    };
}

fn record_name(install: &OsStr) -> Option<(PathBuf, PathBuf)> {
    if install.len() > INSTALL_BYTES {
        return None;
    }
    let named = spelled(Path::new(install));
    let entry = named
        .file_name()
        .filter(|entry| entry.len() <= ENTRY_BYTES)?;
    let below = Path::new(INSTALLS).join(entry);
    if !named.ends_with(&below) {
        return None;
    }
    let mut ahead = named.as_path();
    for _ in below.components() {
        ahead = ahead.parent()?;
    }
    (named.is_absolute() || ahead.as_os_str().is_empty()).then(|| (ahead.to_owned(), below))
}

pub(super) fn lineage_gaps_with(
    envelope: &Object,
    top: &Path,
    calls: &Calls<'_>,
) -> Result<Vec<Text>, Fault> {
    let native = dict_of(get(envelope, "native"));
    let lineage = get(&native, "lineage");
    if matches!(lineage, Value::Null) {
        return Ok(Vec::new());
    }
    let install = get(envelope, "install");
    let unnamed = |what: &str| {
        vec![text!(
            "the envelope names an install ",
            *what,
            ", no committed record under ",
            *INSTALLS
        )]
    };
    let Value::String(spelling) = install else {
        return Ok(unnamed("that is no text"));
    };
    let over = format!("of more than {INSTALL_BYTES} bytes");
    // A text spells each path byte outside UTF-8 as a surrogate escape of three bytes.
    if spelling.as_bytes().len() > 3 * INSTALL_BYTES {
        return Ok(unnamed(&over));
    }
    let name = spelling
        .to_os()
        .filter(|name| !name.as_encoded_bytes().contains(&0))
        .ok_or_else(|| {
            Fault::new(
                "ValueError",
                text!("the install ", shown(install), " names no path"),
            )
        })?;
    if name.len() > INSTALL_BYTES {
        return Ok(unnamed(&over));
    }
    let gap = || {
        vec![text!(
            "the envelope names install ",
            shown(install),
            ", no committed record under ",
            *INSTALLS
        )]
    };
    let Some((ahead, below)) = record_name(&name) else {
        return Ok(gap());
    };
    // For a relative `top`, resolution and spelling comparison share one working-directory
    // snapshot.
    let anchor = if top.is_absolute() {
        Cow::Borrowed(top)
    } else {
        let here = (calls.here)().map_err(|error| Fault::system(Path::new("."), &error))?;
        Cow::Owned(here.join(top))
    };
    let resolved = |path: &Path| paths::resolve(path).map_err(|error| Fault::system(path, &error));
    let root = resolved(&anchor)?;
    if ahead.is_absolute() && ahead != root && ahead != spelled(&anchor) {
        return Ok(gap());
    }
    let installs = root.join(INSTALLS);
    let named = root.join(&below);
    let entry = match (calls.status)(&named) {
        Ok(entry) => entry,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(gap()),
        Err(error) => return Err(Fault::system(&named, &error)),
    };
    let record = resolved(&named)?;
    if !entry.is_file()
        || resolved(&installs)? != installs
        || record.parent() != Some(installs.as_path())
    {
        return Ok(gap());
    }
    (calls.step)();
    let bytes = read_once(&root, &below, READ_LIMIT)?;
    let read = str::from_utf8(&bytes).map_err(|error| {
        Fault::new("UnicodeDecodeError", text!(record, ": ", error.to_string()))
    })?;
    let lines = || read.split(['\n', '\r']);
    let starts = |prefix: &str| lines().any(|line| line.starts_with(prefix));
    if let Some(prefix) = MEASUREMENT_LINES.iter().find(|prefix| starts(prefix)) {
        return Ok(vec![text!(
            "the committed ",
            said(install),
            " holds a line that starts with ",
            prefix.trim_end_matches(": "),
            ", which measures one build; a record's lineage holds Source and Patches alone"
        )]);
    }
    let recorded = LINEAGE_LINES.iter().any(|prefix| starts(prefix));
    for prefix in LINEAGE_LINES.iter().filter(|_| recorded) {
        let mut values = lines().filter_map(|line| line.strip_prefix(prefix));
        let first = values.next();
        let count = usize::from(first.is_some()).saturating_add(values.count());
        let named = prefix.trim_end_matches(": ");
        let held = match (count, first) {
            (1, Some("" | "unrecorded" | "stale")) => {
                text!("a ", named, " line that names no value")
            }
            (1, _) => continue,
            _ => text!(count.to_string(), " lines that start with ", named),
        };
        return Ok(vec![text!(
            "the committed ",
            said(install),
            " holds ",
            held,
            "; a record's lineage holds Source and Patches once each"
        )]);
    }
    let expected = if recorded {
        python::hexdigest(&bytes)
    } else {
        "unrecorded".to_owned()
    };
    if matches!(lineage, Value::String(lineage) if *lineage == expected.as_str()) {
        return Ok(Vec::new());
    }
    Ok(vec![text!(
        "the envelope's lineage ",
        said(lineage),
        " is not ",
        expected,
        ", the identity of the committed ",
        said(install),
        "; the record is stale"
    )])
}

fn rows_lines<'a>(receipt: &'a Object, prefix: &str) -> Vec<&'a Text> {
    let Some(Value::Object(tool)) = receipt.get("tool") else {
        return Vec::new();
    };
    let Some(Value::Array(pins)) = tool.get("provenance") else {
        return Vec::new();
    };
    let prefix = Text::from(prefix);
    pins.iter()
        .filter_map(|pin| match pin {
            Value::String(pin) if pin.starts_with(&prefix) => Some(pin),
            _ => None,
        })
        .collect()
}

fn rows_gaps(domain: Domain, receipt: &Object, envelope: &Object) -> Vec<Text> {
    let native = dict_of(get(envelope, "native"));
    let inputs = dict_of(get(receipt, "inputs"));
    let bound = inputs.get(ARCHIVE_ROWS);
    let (prefix, whose) = match domain {
        Domain::Qemu => (REFERENCE_LINE, "the artifact reference's"),
        Domain::Asan => (MEASURED_LINE, "the lane's measured"),
    };
    let lines = rows_lines(receipt, prefix);
    if lines.len() > 1 {
        return vec![text!(
            "the receipt's tool.provenance holds ",
            lines.len(),
            " lines for ",
            whose,
            " archives_sha256"
        )];
    }
    let stated = lines.first().copied();
    let Some(named) = native.get("archives_sha256") else {
        return match (stated, bound) {
            (None, None) => Vec::new(),
            (Some(line), Some(_)) if *line == UNPROTECTED_REFERENCE => Vec::new(),
            (_, Some(_)) => vec![text!(
                "the receipt binds ",
                *ARCHIVE_ROWS,
                " and the envelope holds no native.archives_sha256"
            )],
            (Some(_), None) => vec![text!(
                "the receipt's tool.provenance holds a line for ",
                whose,
                " archives_sha256, and the receipt binds no digest of ",
                *ARCHIVE_ROWS
            )],
        };
    };
    let digest = match named {
        Value::String(digest) if digest.to_str().is_some_and(is_hex) => digest,
        _ => {
            return vec![text!(
                "the envelope's archives_sha256 ",
                shown(named),
                " is no SHA-256 digest"
            )];
        }
    };
    let mut gaps = match bound {
        None => vec![text!(
            "the envelope names archives_sha256 ",
            digest,
            ", and the receipt binds no digest of ",
            *ARCHIVE_ROWS
        )],
        Some(bound) if python::equal(named, bound) => Vec::new(),
        Some(bound) => vec![text!(
            "the envelope's archives_sha256 ",
            digest,
            " is not ",
            said(bound),
            ", the SHA-256 of the ",
            *ARCHIVE_ROWS,
            " the receipt binds"
        )],
    };
    match domain {
        Domain::Qemu if stated != Some(&protected_reference(digest)) => gaps.push(text!(
            "the envelope names archives_sha256 ",
            digest,
            ", and no line of the receipt's tool.provenance states it as the artifact reference's"
        )),
        Domain::Asan if stated.is_some_and(|line| *line != measured_line(digest)) => {
            gaps.push(text!(
                "the envelope names archives_sha256 ",
                digest,
                ", and the receipt's tool.provenance states another line for the lane's measured \
                 archives_sha256"
            ));
        }
        _ => {}
    }
    gaps
}

/// `unprotected` returns [`UNPROTECTED`] for a receipt whose `qualified` envelope is an object
/// with no `native.archives_sha256`, and `None` for every other receipt.
pub fn unprotected(receipt: &Value) -> Option<&'static str> {
    let Value::Object(receipt) = receipt else {
        return None;
    };
    let Some(Value::Object(envelope)) = receipt.get("qualified") else {
        return None;
    };
    let native = dict_of(get(envelope, "native"));
    native
        .get("archives_sha256")
        .is_none()
        .then_some(UNPROTECTED)
}

/// `run_gap` returns why the envelope's `field` does not name the run or the attempt that `ran`
/// is in the receipt's `ci`: `absent` for a Python-falsy `field`, and a sentence that names
/// both values where `ran` is present, is not null and differs from the field as a text.
fn run_gap(
    envelope: &Object,
    field: &str,
    ran: Option<&Value>,
    absent: &str,
    differs: &str,
) -> Option<Text> {
    let named = get(envelope, field);
    if !python::truthy(named) {
        return Some(Text::from(absent));
    }
    let ran = ran.filter(|ran| !matches!(ran, Value::Null))?;
    (said(named) != said(ran)).then(|| {
        text!(
            "the envelope names ",
            *field,
            " ",
            shown(named),
            *differs,
            shown(ran)
        )
    })
}

/// `envelope_gaps` returns why `envelope`, the `qualified` record of `receipt`, leaves the
/// receipt of `domain` unqualified, in this order: a `domain` other than the lane's; no
/// `attempt`, or one other than the receipt's `ci.GITHUB_RUN_ATTEMPT`; no `run`, or one other
/// than the receipt's `ci.GITHUB_RUN_ID`; the Python-falsy fields of [`ENVELOPE`] and of the
/// domain, in one sentence; each filled field that is off its one admissible value or whose
/// record leaves a member unfilled; the gaps of [`basis_gaps`], [`lineage_gaps`] and
/// [`rows_gaps`]; and each target under the inventory's `required` of the domain for which
/// the receipt's `bounds.targets` attribute no executed test to a required module.
///
/// # Errors
///
/// `envelope_gaps` returns an `AttributeError` fault for a `receipt` that is no object and for a
/// Python-truthy `ci` that is no object, the faults of [`basis_gaps`] and of
/// [`lineage_gaps`], and a fault for an inventory whose entry of the domain is absent or no
/// object, whose `required` is no object, or whose target lacks `modules` or holds modules that
/// Python cannot iterate, use as a key or order.
pub fn envelope_gaps(
    domain: Domain,
    receipt: &Value,
    envelope: &Object,
    inventory: &Value,
    top: &Path,
) -> Result<Vec<Text>, Fault> {
    let receipt = members(receipt)?;
    let job = domain.name();
    let mut gaps = Vec::new();
    let named = get(envelope, "domain");
    if !matches!(named, Value::String(named) if *named == job) {
        gaps.push(text!(
            "the envelope names domain ",
            shown(named),
            ", expected ",
            Text::from(job).repr()
        ));
    }
    let ci = run_of(receipt)?;
    gaps.extend(run_gap(
        envelope,
        "attempt",
        ci.get("GITHUB_RUN_ATTEMPT"),
        "the envelope names no run attempt",
        ", the run is attempt ",
    ));
    gaps.extend(run_gap(
        envelope,
        "run",
        ci.get("GITHUB_RUN_ID"),
        "the envelope names no run",
        ", the receipt is of run ",
    ));
    let added: &[(&str, Admissible)] = match domain {
        Domain::Asan => &ASAN,
        Domain::Qemu => &QEMU,
    };
    let fields = || ENVELOPE.iter().chain(added);
    let missing: Vec<&str> = fields()
        .map(|(field, _)| *field)
        .filter(|field| !filled(envelope, field))
        .collect();
    if !missing.is_empty() {
        gaps.push(text!("the envelope lacks ", names(missing.iter().copied())));
    }
    for (field, admissible) in fields() {
        if missing.contains(field) {
            continue;
        }
        let held = get(envelope, field);
        match admissible {
            Admissible::Filled => {}
            Admissible::Record(required) => {
                let record = dict_of(held);
                let unfilled: Vec<&str> = required
                    .iter()
                    .copied()
                    .filter(|name| !filled(&record, name))
                    .collect();
                if !unfilled.is_empty() {
                    gaps.push(text!("the envelope's ", *field, " lacks ", names(unfilled)));
                }
            }
            Admissible::Exactly(value) => {
                if !matches!(held, Value::String(held) if *held == *value) {
                    gaps.push(text!(
                        "the envelope names ",
                        *field,
                        " ",
                        shown(held),
                        ", expected ",
                        Text::from(*value).repr()
                    ));
                }
            }
        }
    }
    gaps.extend(basis_gaps(domain, envelope, &missing, inventory)?);
    gaps.extend(lineage_gaps(envelope, top)?);
    gaps.extend(rows_gaps(domain, receipt, envelope));
    gaps.extend(unattributed(receipt, member(inventory, job)?)?);
    Ok(gaps)
}

/// `unattributed` returns one sentence for each target under `required` of `entry`, the
/// inventory's entry of the domain, whose required `modules` include one with no Python-truthy
/// count under `bounds.targets.<target>.witnesses.executed_modules` of `receipt`. The sentence lists those modules in Python's sorted order. A member of that path
/// that is no object reads as an empty one.
fn unattributed(receipt: &Object, entry: &Value) -> Result<Vec<Text>, Fault> {
    let Some(required) = members(entry)?.get("required") else {
        return Ok(Vec::new());
    };
    let bounds = dict_of(get(receipt, "bounds"));
    let targets = dict_of(get(&bounds, "targets"));
    let mut gaps = Vec::new();
    for (target, witnesses) in members(required)?.iter() {
        let run = dict_of(targets.get_text(target).unwrap_or(&Value::Null));
        let witnessed = dict_of(get(&run, "witnesses"));
        let executed = dict_of(get(&witnessed, "executed_modules"));
        let mut lacking = Vec::new();
        for module in iterated(member(witnesses, "modules")?)?.iter() {
            let attributed = match key(module)? {
                Value::String(name) => executed.get_text(name).is_some_and(python::truthy),
                _ => false,
            };
            if !attributed {
                lacking.push(module.clone());
            }
        }
        let lacking = python::sorted(lacking).map_err(|pair| {
            Fault::new(
                "TypeError",
                format!(
                    "the required modules of {target} hold a {} and a {}, which have no order",
                    python::type_name(&pair.later),
                    python::type_name(&pair.earlier)
                ),
            )
        })?;
        if !lacking.is_empty() {
            gaps.push(text!(
                target,
                " attributes no executed test to the required modules ",
                shown(&Value::Array(lacking))
            ));
        }
    }
    Ok(gaps)
}

fn unfilled<'a>(record: &Object, names: &[&'a str]) -> Vec<&'a str> {
    names
        .iter()
        .copied()
        .filter(|name| !filled(record, name))
        .collect()
}

/// `texts` returns the members of `holder[name]` that are texts, in Python's iteration order. A
/// value that is absent or Python-falsy holds none.
///
/// # Errors
///
/// `texts` returns a `TypeError` fault for a number or `true`, which Python cannot iterate.
fn texts(holder: &Object, name: &str) -> Result<Vec<Text>, Fault> {
    let listed = get(holder, name);
    if !python::truthy(listed) {
        return Ok(Vec::new());
    }
    Ok(iterated(listed)?
        .iter()
        .filter_map(|member| match member {
            Value::String(text) => Some(text.clone()),
            _ => None,
        })
        .collect())
}

fn is_zero(value: &Value) -> bool {
    matches!(value, Value::Integer(_)) && python::equal(value, &Value::Integer(Integer::from(0u64)))
}

pub(super) fn evidence_text(evidence: &Path, name: &str, bytes: Vec<u8>) -> Result<String, Fault> {
    String::from_utf8(bytes).map(newlines).map_err(|error| {
        Fault::new(
            "UnicodeDecodeError",
            text!(named(evidence, name), ": ", error.utf8_error().to_string()),
        )
    })
}

/// `console_gaps` returns why the guest lane's logged console does not support the `guest`
/// record of `receipt`. [`console_lines`] splits the text after the first newline in `console`.
/// At [`CONSOLE_BYTES`] characters or more, `console_gaps` returns only the character-limit gap.
/// Below that, at more than [`CONSOLE_LINES`] lines, it returns only the line-limit gap.
/// Otherwise, `console_gaps` returns these gaps in order: the
/// gaps of [`namespace_gaps`] over every report against `ids`; more counted reports than
/// [`REPORT_BOUND`]; the first
/// [`REPORT_BOUND`] counted reports other than the record's `reports`; no handshake, or one
/// whose facts are not the record's `ready`; an exit other than one `exit 0` report, or else a
/// record whose `guest_exit` is not the integer 0; and a summary other than one passing test. A
/// `guest` that is no object reads as an empty record.
///
/// # Errors
///
/// `console_gaps` propagates faults from `members(receipt)`.
pub fn console_gaps(receipt: &Value, console: &str, ids: &[Text]) -> Result<Vec<Text>, Fault> {
    console_gaps_with(receipt, console, ids, console_lines)
}

pub(super) fn console_gaps_with<'a>(
    receipt: &Value,
    console: &'a str,
    ids: &[Text],
    table: impl FnOnce(&'a str) -> Vec<&'a str>,
) -> Result<Vec<Text>, Fault> {
    let receipt = members(receipt)?;
    let log = console.split_once('\n').map_or("", |(_, log)| log);
    if log.len() >= CONSOLE_BYTES && log.chars().count() >= CONSOLE_BYTES {
        return Ok(vec![text!(
            "the log reached its bound of ",
            CONSOLE_BYTES,
            " characters"
        )]);
    }
    if over_lines(log) {
        return Ok(vec![text!(
            "the log holds more than ",
            CONSOLE_LINES,
            " lines"
        )]);
    }
    let lines = table(log);
    let guest = dict_of(get(receipt, "guest"));
    let reports: Vec<&str> = console_entries(&lines)
        .into_iter()
        .map(|(_, report)| report)
        .collect();
    let mut gaps: Vec<Text> = namespace_gaps(&reports, ids)
        .into_iter()
        .map(Text::from)
        .collect();
    if overflowed(&lines) {
        gaps.push(text!(
            "the report count exceeded its bound of ",
            REPORT_BOUND
        ));
    }
    let mut kept = console_reports(&lines);
    kept.truncate(REPORT_BOUND);
    let recorded = match get(&guest, "reports") {
        Value::Array(recorded) => recorded.len() == kept.len()
            && recorded.iter().zip(&kept).all(
                |(recorded, report)| matches!(recorded, Value::String(text) if *text == *report),
            ),
        other => !python::truthy(other) && kept.is_empty(),
    };
    if !recorded {
        gaps.push(Text::from(
            "the console's reports differ from the guest record",
        ));
    }
    let ready = console_ready(&lines);
    let stated = get(&guest, "ready");
    if !ready.is_some_and(|facts| matches!(stated, Value::String(text) if *text == facts)) {
        let ready = ready.map_or(Value::Null, |facts| Value::String(Text::from(facts)));
        gaps.push(text!(
            "the console's handshake ",
            shown(&ready),
            " differs from the guest record's ready facts"
        ));
    }
    match console_exit(&lines) {
        Some(0) if is_zero(get(&guest, "guest_exit")) => {}
        Some(0) => gaps.push(Text::from(
            "the guest record's exit differs from the console's",
        )),
        exited => {
            let exited = exited.map_or_else(|| "None".to_owned(), |code| code.to_string());
            gaps.push(text!("the guest reports exit ", exited, ", not one exit 0"));
        }
    }
    let ran = console_summary(&lines);
    if !passing_summary(&ran) {
        gaps.push(text!(
            "the guest's test summary ",
            names(ran.iter().copied()),
            " is not one passing test"
        ));
    }
    Ok(gaps)
}

/// `guest_gaps` returns why the `guest` record of a guest lane's `receipt` leaves it
/// unqualified. A `guest` that is no object is the one gap. Else the gaps are, in order: an
/// outcome other than [`GUEST_PASS`]; a `qemu_exit` other than the integer 0; a receipt with no
/// CI run and attempt, or a record that names another run or another attempt; an initrd digest
/// other than the `initrd.sha256` of `envelope`, or an envelope with none; ready facts that
/// state no `kernel`, `modules` or `iommu`; reports that lack the ordered witnesses of
/// [`guest_binder::REPORTS`]; the gaps of [`namespace_gaps`] against `ids`; a
/// `reports_overflow` other than `false`; a Python-truthy `console_truncated`;
/// no report of a controller with its IOMMU group; unfilled identity fields; inputs with no
/// digest; no `qemu_version`; an `argv` without the IOMMU settings; bounds other than the
/// measured guest resources of `envelope`; unfilled bounds, or else an accelerator other than
/// the envelope's `host.accel`; and backing that is unrecorded or was left behind. A nested
/// member that is no object reads as an empty record.
///
/// A report that holds a lone surrogate reaches the witness rules with the surrogate written as
/// its `\udXXX` escape, so it equals no witness.
///
/// # Errors
///
/// `guest_gaps` returns an `AttributeError` fault for a `receipt` that is no object and for a
/// Python-truthy `ci` that is no object, and a `TypeError` fault for `reports` or
/// an `argv` that is a number or `true`.
pub fn guest_gaps(receipt: &Value, envelope: &Object, ids: &[Text]) -> Result<Vec<Text>, Fault> {
    let receipt = members(receipt)?;
    let Some(Value::Object(guest)) = receipt.get("guest") else {
        return Ok(vec![Text::from(
            "the receipt carries no guest record; the harness wrote no guest.json",
        )]);
    };
    let mut gaps = Vec::new();
    let outcome = get(guest, "outcome");
    if !matches!(outcome, Value::String(outcome) if *outcome == GUEST_PASS) {
        gaps.push(text!(
            "the guest run ended ",
            shown(outcome),
            ": ",
            said(get(guest, "reason"))
        ));
    }
    let qemu_exit = get(guest, "qemu_exit");
    if !is_zero(qemu_exit) {
        gaps.push(text!(
            "the guest record's QEMU exit is ",
            shown(qemu_exit),
            ", not the integer 0"
        ));
    }
    let ci = run_of(receipt)?;
    let stated = |name: &str| ci.get(name).filter(|value| !matches!(value, Value::Null));
    match (stated("GITHUB_RUN_ATTEMPT"), stated("GITHUB_RUN_ID")) {
        (Some(ran), Some(run_id)) => {
            let named = get(guest, "run_id");
            if said(named) != said(run_id) {
                gaps.push(text!(
                    "the guest record names run ",
                    shown(named),
                    ", the receipt is of run ",
                    shown(run_id)
                ));
            }
            let named = get(guest, "run_attempt");
            if said(named) != said(ran) {
                gaps.push(text!(
                    "the guest record names attempt ",
                    shown(named),
                    ", the run is attempt ",
                    shown(ran)
                ));
            }
        }
        _ => gaps.push(Text::from(
            "the guest run has no CI run ID and attempt; the guest domain credits a CI run alone",
        )),
    }
    let inputs = dict_of(get(guest, "inputs"));
    let initrd = dict_of(get(&inputs, "initrd"));
    let ran_initrd = get(&initrd, "sha256");
    let lane_initrd = dict_of(get(envelope, "initrd"));
    let built = get(&lane_initrd, "sha256");
    if !python::truthy(built) || !python::equal(ran_initrd, built) {
        gaps.push(text!(
            "the guest ran initrd ",
            shown(ran_initrd),
            ", not the one the lane built at this revision (",
            shown(built),
            ")"
        ));
    }
    gaps.extend(fact_gap(get(guest, "ready")));
    let reports = texts(guest, "reports")?;
    let plain: Vec<Cow<'_, str>> = reports.iter().map(plain).collect();
    if !ordered(&plain) {
        let reports = reports.iter().cloned().map(Value::String).collect();
        gaps.push(text!(
            "the guest reports ",
            shown(&Value::Array(reports)),
            " lack the ordered witnesses ",
            names(guest_binder::REPORTS)
        ));
    }
    gaps.extend(namespace_gaps(&plain, ids).into_iter().map(Text::from));
    match get(guest, "reports_overflow") {
        Value::Bool(false) => {}
        Value::Bool(true) => gaps.push(Text::from("the guest report count exceeded its bound")),
        other => gaps.push(text!(
            "the guest record states no report overflow flag: ",
            shown(other)
        )),
    }
    if filled(guest, "console_truncated") {
        gaps.push(Text::from("the guest console passed its log's bound"));
    }
    let grouped =
        |report: &Cow<'_, str>| report.starts_with("controller ") && report.contains(" group ");
    if !plain.iter().any(grouped) {
        gaps.push(Text::from(
            "the guest reports name no controller with its IOMMU group",
        ));
    }
    gaps.extend(setting_gaps(guest, &inputs, envelope)?);
    Ok(gaps)
}

fn plain(report: &Text) -> Cow<'_, str> {
    report
        .to_str()
        .map_or_else(|| Cow::Owned(report.to_string()), Cow::Borrowed)
}

/// `fact_gap` returns the sentence that lists which of `kernel`, `modules` and `iommu` the ready
/// facts leave unstated. The facts are the words of `ready` that hold `=`, each split at its
/// first `=`, and a later fact of one name replaces an earlier one. A Python-falsy `ready`
/// states none, and any other value that is no text is read by its text.
fn fact_gap(ready: &Value) -> Option<Text> {
    let stated = if python::truthy(ready) {
        said(ready)
    } else {
        Text::new()
    };
    let facts: Vec<(Text, Text)> = stated
        .split()
        .iter()
        .filter(|fact| fact.as_bytes().contains(&b'='))
        .map(|fact| fact.partition(b'='))
        .collect();
    let unstated: Vec<&str> = ["kernel", "modules", "iommu"]
        .into_iter()
        .filter(|name| {
            let fact = facts.iter().rev().find(|(stated, _)| *stated == *name);
            !fact.is_some_and(|(_, value)| !value.is_empty())
        })
        .collect();
    (!unstated.is_empty()).then(|| text!("the guest's ready facts state no ", names(unstated)))
}

/// `setting_gaps` returns the gaps of the guest record's identity, input digests, QEMU version,
/// argument vector, bounds and backing, in that order. `inputs` is the record's `inputs`.
fn setting_gaps(guest: &Object, inputs: &Object, envelope: &Object) -> Result<Vec<Text>, Fault> {
    let mut gaps = Vec::new();
    let identity = dict_of(get(guest, "identity"));
    let missing = unfilled(&identity, &["volume", "instance", "model", "pci"]);
    if !missing.is_empty() {
        gaps.push(text!("the guest identity lacks ", names(missing)));
    }
    let unhashed: Vec<&str> = ["qemu", "kernel", "initrd"]
        .into_iter()
        .filter(|name| !filled(&dict_of(get(inputs, name)), "sha256"))
        .collect();
    if !unhashed.is_empty() {
        gaps.push(text!(
            "the guest inputs ",
            names(unhashed),
            " carry no digest"
        ));
    }
    if !filled(guest, "qemu_version") {
        gaps.push(Text::from("the guest record lacks qemu_version"));
    }
    let argv = texts(guest, "argv")?;
    let holds = |setting: &str| argv.iter().any(|word| word.contains(&Text::from(setting)));
    if !holds("intel-iommu") || !holds("intel_iommu=on") {
        gaps.push(Text::from(
            "the guest ran without the IOMMU settings (an intel-iommu device and intel_iommu=on)",
        ));
    }
    let none = Value::Object(Object::new());
    let bounds = match get(guest, "bounds") {
        bounds @ Value::Object(_) => bounds,
        _ => &none,
    };
    gaps.extend(guest_resource_gaps(get(envelope, "measured"), bounds));
    let bounds = dict_of(bounds);
    let short = unfilled(
        &bounds,
        &[
            "memory_mib",
            "cpus",
            "backing_mib",
            "handshake_seconds",
            "deadline_seconds",
            "accel",
        ],
    );
    let host = dict_of(get(envelope, "host"));
    let (ran, named) = (get(&bounds, "accel"), get(&host, "accel"));
    if !short.is_empty() {
        gaps.push(text!("the guest bounds lack ", names(short)));
    } else if !python::equal(ran, named) {
        gaps.push(text!(
            "the guest ran under accelerator ",
            shown(ran),
            ", the envelope names ",
            shown(named)
        ));
    }
    let backing = dict_of(get(guest, "backing"));
    let cleanup = dict_of(get(guest, "cleanup"));
    if !filled(&backing, "bytes") || !filled(&cleanup, "backing_removed") {
        gaps.push(Text::from(
            "the guest backing is unrecorded or was left behind",
        ));
    }
    Ok(gaps)
}

/// `qualification_gaps` returns the refusals, each a code and its reason, that the receipt of
/// an enveloped `domain` earns: `unqualified` for a `qualified` that is no object, or else for
/// each gap of [`envelope_gaps`]; for the guest lane also `unqualified` for each gap of
/// [`guest_gaps`], judged against an empty envelope where the receipt carries none; then
/// `missing-result` for each test of [`required_controls`] that `receipt.executed` lacks.
///
/// # Errors
///
/// `qualification_gaps` returns the faults of [`envelope_gaps`], [`namespace_ids`],
/// [`guest_gaps`] and [`required_controls`], and a `TypeError` fault for an `executed` or a list
/// of required tests that Python cannot iterate and for a member of either that is an array or
/// an object.
pub fn qualification_gaps(
    domain: Domain,
    receipt: &Value,
    inventory: &Value,
    top: &Path,
) -> Result<Vec<(&'static str, Text)>, Fault> {
    let held = members(receipt)?;
    let envelope = match held.get("qualified") {
        Some(Value::Object(envelope)) => Some(envelope),
        _ => None,
    };
    let mut gaps = match envelope {
        Some(envelope) => envelope_gaps(domain, receipt, envelope, inventory, top)?,
        None => vec![Text::from(
            "the receipt carries no qualified envelope; the lane wrote no readable qualified.json",
        )],
    };
    if domain == Domain::Qemu {
        let ids = namespace_ids(inventory)?;
        gaps.extend(guest_gaps(
            receipt,
            envelope.unwrap_or(&Object::new()),
            &ids,
        )?);
    }
    let mut refusals: Vec<(&'static str, Text)> =
        gaps.into_iter().map(|gap| ("unqualified", gap)).collect();
    let executed = Executed::of(held)?;
    for (target, tests) in required_controls(domain, inventory)? {
        for test in iterated(tests)?.iter() {
            if executed.lacks(test)? {
                refusals.push((
                    "missing-result",
                    text!(
                        "the ",
                        target,
                        " control ",
                        said(test),
                        " has no ok outcome"
                    ),
                ));
            }
        }
    }
    Ok(refusals)
}
