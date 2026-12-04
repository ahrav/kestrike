//! [`judge_launch`] judges one launched role's receipt against the identity its caller supplies, and
//! [`judge`] judges a profile's receipts from the arguments of the lane's command `judge`. Each reads
//! the manifest once and runs the caller's registry check over that manifest's `profiles` on every
//! call, ahead of any reason, so a manifest the check refuses earns no judgment.

use std::ffi::OsString;
use std::fmt;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::Path;

use super::constants::manifest_path;
use super::error::Error;
use super::manifest::read_checked;
use super::profile::judge_profile;
use super::record::{member, recorded_row, shaped};
use super::shape::{Fault, kind};
use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, Reads, any, unrecognized};
use crate::fixtures::close;
use crate::json::{self, Object, Value};
use crate::paths;
use crate::python::{equal, iterated, repr, truthy};
use crate::text::{Text, text};

/// The members of a launch's identity that [`judge_launch`] compares with the receipt's section, in
/// the order of its reasons.
const NAMED: [&str; 4] = ["profile", "role", "episode", "revision"];

#[derive(Debug)]
pub enum LaunchError<E> {
    /// The manifest's read failed with [`Error::System`], or its check refused it.
    Manifest(Error),
    /// The caller's registry check returned this error.
    Registry(E),
    /// A fault text of [`judge_launch`] or of [`judge_profile`].
    Fault(Text),
}

impl<E: fmt::Display> fmt::Display for LaunchError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Manifest(error) => error.fmt(f),
            Self::Registry(error) => error.fmt(f),
            Self::Fault(fault) => fault.fmt(f),
        }
    }
}

/// `judged_manifest` reads the manifest at `path` with [`read_checked`], then runs `registry` over its
/// `profiles`, and returns the checked document and the digest of its bytes.
fn judged_manifest<E>(
    path: &Path,
    registry: impl FnOnce(&Value) -> Result<(), E>,
) -> Result<(Object, Text), LaunchError<E>> {
    let (document, digest) = read_checked(path, close).map_err(LaunchError::Manifest)?;
    let Value::Object(document) = document else {
        unreachable!("a checked manifest is an object")
    };
    registry(checked(&document, "profiles")).map_err(LaunchError::Registry)?;
    Ok((document, Text::from(digest)))
}

/// The member `key` of a manifest that [`super::check_manifest`] accepted, which holds `platforms`
/// and `profiles`.
fn checked<'d>(document: &'d Object, key: &str) -> &'d Value {
    document
        .get(key)
        .expect("a checked manifest holds its platforms and its profiles")
}

/// `judge_launch` returns the reasons that `receipt`, one role's receipt, earns no credit as the run
/// its caller launched under `expected`, and none where it credits. `expected` is an object of the
/// launch's `profile`, `role`, `episode` and `revision` and the `mappings` facts of the file the
/// caller supplied; the judgment reads the launch's identity from `expected` alone.
///
/// It reads the manifest at `manifest` with [`read_checked`] and calls `registry` once with its
/// `profiles`. A receipt, or a `hardware` of it, that is no object reads as an empty section. The
/// reasons come in this order: one for each of `profile`, `role`, `episode` and `revision` that the
/// section records otherwise than `expected`, or omits, by Python's `!=`; one where the section's
/// `cases`, read as `cases or []`, give no entry or an entry whose `mappings` differs from the
/// expected facts, a non-object entry giving none; then, where the manifest declares no profile
/// named `expected.profile`, a reason naming it, and otherwise the reasons of [`judge_profile`] over
/// the one receipt under no revision.
///
/// # Errors
///
/// [`LaunchError::Manifest`] for the read's errors, [`LaunchError::Registry`] for the error of
/// `registry`, and [`LaunchError::Fault`] for an `expected` that is no object or lacks one of its
/// five members, truthy `cases` that hold no items, an `expected.profile` that is an array or an
/// object, and a fault of [`judge_profile`].
pub fn judge_launch<E>(
    manifest: &Path,
    receipt: &Value,
    expected: &Value,
    registry: impl FnOnce(&Value) -> Result<(), E>,
) -> Result<Vec<Text>, LaunchError<E>> {
    let (document, digest) = judged_manifest(manifest, registry)?;
    launched(&document, &digest, receipt, expected).map_err(LaunchError::Fault)
}

/// `launched` judges `receipt` against `expected` as [`judge_launch`] states, over the checked
/// manifest `document` whose bytes have the SHA-256 `digest`.
fn launched(
    document: &Object,
    digest: &Text,
    receipt: &Value,
    expected: &Value,
) -> Result<Vec<Text>, Text> {
    let Value::Object(expected) = expected else {
        return Err(shaped(
            "the launched identity",
            &Fault::Keyed(kind(expected)),
        ));
    };
    let launched = |name: &str| member(expected, "the launched identity", name);
    let section = match receipt {
        Value::Object(receipt) => match receipt.get("hardware") {
            Some(Value::Object(section)) => Some(section),
            _ => None,
        },
        _ => None,
    };
    let recorded_at = |name: &str| section.and_then(|section| section.get(name));
    let mut reasons = Vec::new();
    for name in NAMED {
        let (recorded, expected) = (recorded_at(name).unwrap_or(&Value::Null), launched(name)?);
        if !equal(recorded, expected) {
            reasons.push(text!(
                "the receipt names ",
                name,
                " ",
                repr(recorded),
                ", not the launched ",
                repr(expected)
            ));
        }
    }
    let entries = match recorded_at("cases") {
        Some(cases) if truthy(cases) => iterated(cases)
            .ok_or_else(|| shaped("the receipt's `cases`", &Fault::Iterated(kind(cases))))?
            .into_owned(),
        _ => Vec::new(),
    };
    let recorded: Vec<Value> = entries
        .iter()
        .map(|entry| match entry {
            Value::Object(entry) => entry.get("mappings").cloned().unwrap_or(Value::Null),
            _ => Value::Null,
        })
        .collect();
    let mappings = launched("mappings")?;
    if recorded.is_empty() || recorded.iter().any(|facts| !equal(facts, mappings)) {
        reasons.push(text!(
            "the receipt records mappings ",
            repr(&Value::Array(recorded)),
            ", not the launched ",
            repr(mappings)
        ));
    }
    let profile = launched("profile")?;
    let declared = match profile {
        Value::String(name) => profiles(document)
            .get_text(name)
            .map(|declared| (name, declared)),
        Value::Array(_) | Value::Object(_) => {
            return Err(shaped(
                "the launched `profile`",
                &Fault::Hashed(kind(profile)),
            ));
        }
        _ => None,
    };
    let Some((name, declared)) = declared else {
        reasons.push(text!("the manifest declares no profile ", repr(profile)));
        return Ok(reasons);
    };
    reasons.extend(judge_profile(
        checked(document, "platforms"),
        name,
        declared,
        std::slice::from_ref(receipt),
        digest,
        None,
    )?);
    Ok(reasons)
}

/// The `profiles` object of a checked manifest `document`.
fn profiles(document: &Object) -> &Object {
    match checked(document, "profiles") {
        Value::Object(profiles) => profiles,
        _ => unreachable!("a checked manifest's profiles are an object"),
    }
}

const TOOL: &str = "hardware-lane.py judge";
const USAGE: &str = concat!(
    "usage: hardware-lane.py judge [-h] [--manifest MANIFEST] --profile PROFILE\n",
    "                              [--revision REVISION]\n",
    "                              receipts [receipts ...]",
);
const HELP: &str = concat!(
    "usage: hardware-lane.py judge [-h] [--manifest MANIFEST] --profile PROFILE\n",
    "                              [--revision REVISION]\n",
    "                              receipts [receipts ...]\n\n",
    "positional arguments:\n",
    "  receipts\n\n",
    "optional arguments:\n",
    "  -h, --help           show this help message and exit\n",
    "  --manifest MANIFEST\n",
    "  --profile PROFILE\n",
    "  --revision REVISION\n",
);

const fn valued(names: &'static [&'static str], required: bool) -> Opt {
    Opt {
        names,
        kind: Kind::Value {
            required,
            check: any,
        },
    }
}

const OPTIONS: [Opt; 5] = [
    Opt {
        names: &["-h", "--help"],
        kind: Kind::Help,
    },
    valued(&["--manifest"], false),
    valued(&["--profile"], true),
    valued(&["--revision"], false),
    Opt {
        names: &["receipts"],
        kind: Kind::Positional,
    },
];

/// `args` holds the arguments after `judge`: `--profile` (required), `--manifest` (by default
/// `<top>/scripts/hardware-profiles.json`), `--revision` and one or more receipt paths. `judge` reads
/// the manifest once, calls `registry` once with its `profiles`, reads and decodes each receipt whole
/// as UTF-8 JSON in order, looks the profile up, and calls `revision` where `--revision` is absent or
/// empty. It then judges the receipts with [`judge_profile`] under that revision.
///
/// `judge` writes one line to `out` and returns the corresponding exit code:
/// `<profile>: credited on platform row <row>` and 0, with the platform row the first receipt's
/// section records, or `None`; `<profile>: not credited: <reasons joined by "; ">` and 1; or
/// `rejected input: <sentence>` and 2, where the manifest cannot be read or is refused, `registry` or
/// `revision` fails, a receipt cannot be read or decoded, the manifest declares no such profile, or
/// [`judge_profile`] returns a fault. A usage fault writes the reader's usage and refusal to `err`
/// and returns 2; `-h` writes the help to `out` and returns 0.
///
/// # Errors
///
/// `judge` returns the error of a failed write or flush of `out` or `err`.
pub fn judge<E: fmt::Display, R: fmt::Display>(
    args: &[OsString],
    top: &Path,
    registry: impl FnOnce(&Value) -> Result<(), E>,
    revision: impl FnOnce() -> Result<String, R>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> io::Result<u8> {
    let reader = Reader::new(TOOL, USAGE, HELP, Prefixes::Select, &OPTIONS);
    let (values, receipts) = match reader.parse_known(args) {
        Parsed::Run((values, extras)) => match leftovers(&reader, extras) {
            Ok(more) => {
                let first = values
                    .get("receipts")
                    .expect("the reader requires a receipt");
                let receipts: Vec<OsString> =
                    std::iter::once(first.to_owned()).chain(more).collect();
                (values, receipts)
            }
            Err(refusal) => return written(err, &refusal, 2),
        },
        Parsed::Help(help) => return written(out, &help, 0),
        Parsed::Refused { code, text } => return written(err, &text, code),
    };
    let profile = Text::from_os(
        values
            .get("--profile")
            .expect("the reader requires --profile"),
    );
    let manifest = values
        .get("--manifest")
        .map_or_else(|| manifest_path(top), |given| given.into());
    let given = values.get("--revision").map(Text::from_os);
    let given = given.filter(|given| !given.is_empty());
    let (code, line) = match judged(&manifest, &profile, &receipts, given, registry, revision) {
        Ok(judged) => judged,
        Err(sentence) => (2, text!("rejected input: ", sentence)),
    };
    written(out, &format!("{line}\n"), code)
}

/// `leftovers` returns the arguments of `extras` that `reader` reads as values, each a receipt path,
/// and skips `--`. An argument that `reader` reads as an option, known or unknown, joins the one
/// refusal of unrecognized arguments; a failed read returns the refusal of its message.
fn leftovers(reader: &Reader<'_>, extras: Vec<OsString>) -> Result<Vec<OsString>, String> {
    let (mut receipts, mut unknown) = (Vec::new(), Vec::new());
    for extra in extras {
        match reader.reads(&extra) {
            Ok(Reads::Value) => receipts.push(extra),
            Ok(Reads::End) => {}
            Ok(Reads::Option | Reads::Unknown) => unknown.push(extra),
            Err(message) => return Err(refusal(reader, message)),
        }
    }
    if unknown.is_empty() {
        Ok(receipts)
    } else {
        Err(refusal(reader, unrecognized(&unknown)))
    }
}

fn refusal(reader: &Reader<'_>, message: String) -> String {
    match reader.refuse::<()>(message) {
        Parsed::Refused { text, .. } => text,
        Parsed::Run(()) | Parsed::Help(_) => unreachable!("a refusal is refused"),
    }
}

fn written(stream: &mut dyn Write, text: &str, code: u8) -> io::Result<u8> {
    stream.write_all(text.as_bytes())?;
    stream.flush()?;
    Ok(code)
}

/// After [`judge`] parses the arguments, `judged` returns the exit code and output line, or the
/// sentence of a rejected input.
fn judged<E: fmt::Display, R: fmt::Display>(
    manifest: &Path,
    profile: &Text,
    paths: &[OsString],
    given: Option<Text>,
    registry: impl FnOnce(&Value) -> Result<(), E>,
    revision: impl FnOnce() -> Result<String, R>,
) -> Result<(u8, Text), Text> {
    let (document, digest) = judged_manifest(manifest, registry).map_err(|error| match error {
        LaunchError::Manifest(Error::System(error)) => text!(
            "the hardware manifest ",
            Text::from_os(manifest.as_os_str()).repr(),
            " cannot be read: ",
            error.to_string()
        ),
        LaunchError::Manifest(Error::Refused(sentence)) | LaunchError::Fault(sentence) => sentence,
        LaunchError::Manifest(error) => Text::from(error.to_string()),
        LaunchError::Registry(error) => Text::from(error.to_string()),
    })?;
    let receipts = paths
        .iter()
        .map(read_receipt)
        .collect::<Result<Vec<Value>, Text>>()?;
    let Some(declared) = profiles(&document).get_text(profile) else {
        return Err(text!("KeyError: ", profile.repr()));
    };
    let revision = match given {
        Some(given) => given,
        None => Text::from(revision().map_err(|error| Text::from(error.to_string()))?),
    };
    let reasons = judge_profile(
        checked(&document, "platforms"),
        profile,
        declared,
        &receipts,
        &digest,
        Some(&revision),
    )?;
    if !reasons.is_empty() {
        let reasons = Text::join("; ", &reasons);
        return Ok((1, text!(profile, ": not credited: ", reasons)));
    }
    let row = match receipts.first() {
        Some(Value::Object(receipt)) => match receipt.get("hardware") {
            Some(Value::Object(section)) => recorded_row(section).cloned(),
            _ => None,
        },
        _ => None,
    };
    let row = row.unwrap_or_else(|| Text::from("None"));
    Ok((0, text!(profile, ": credited on platform row ", row)))
}

/// `read_receipt` opens `path` as a pure POSIX path, as [`read_checked`] opens the manifest, reads
/// the file whole and decodes its bytes as strict UTF-8 holding one JSON document.
fn read_receipt(path: &OsString) -> Result<Value, Text> {
    let named = Text::from_os(path).repr();
    let unread = |error: io::Error| {
        text!(
            "the receipt ",
            named,
            " cannot be read: ",
            error.to_string()
        )
    };
    let spelled = OsString::from_vec(paths::pure_os(path.as_bytes()));
    let mut file = File::open(spelled).map_err(unread)?;
    let mut bytes = Vec::new();
    let read = file.read_to_end(&mut bytes);
    close(file).map_err(unread)?;
    read.map_err(unread)?;
    let text = std::str::from_utf8(&bytes).map_err(|error| {
        text!(
            "the receipt ",
            named,
            " is not UTF-8 from byte ",
            error.valid_up_to()
        )
    })?;
    json::parse(text).map_err(|error| {
        text!(
            "the receipt ",
            named,
            " is no JSON document: ",
            error.to_string()
        )
    })
}

#[cfg(test)]
#[path = "judge_tests.rs"]
mod tests;
