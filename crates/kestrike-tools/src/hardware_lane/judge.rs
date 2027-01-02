//! [`judge_launch`] judges one launched role's receipt against the identity its caller supplies, and
//! [`judge`] judges a profile's receipts from the arguments of the lane's command `judge`. Each reads
//! the manifest once and runs the caller's registry check over that manifest's `profiles` on every
//! call, ahead of any reason, so a manifest the check refuses earns no judgment. [`judge`] reads each
//! receipt by its path and credits it only beside the files which `run_files`
//! reads from that path, and credits a profile only where the log beside each receipt holds the
//! exit events of every receipt; [`judge_launch`] takes a decoded receipt and reads no file of a
//! run.

use std::borrow::Cow;
use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use super::constants::manifest_path;
use super::error::Error;
use super::manifest::{read_checked, read_open};
use super::profile::judge_profile;
use super::record::{keyed, listed, member, recorded_row, shaped};
use super::shape::{self, Fault, index_by, kind};
use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, Reads, any, unrecognized};
use crate::fixtures::close;
use crate::json::{self, Object, Value};
use crate::paths;
use crate::python::{equal, iterated, repr, say, truthy};
use crate::text::{Text, text};

mod run_files;

/// The members of a launch's identity that [`judge_launch`] compares with the receipt's section, in
/// the order of its reasons.
const NAMED: [&str; 4] = ["profile", "role", "episode", "revision"];

/// The error of [`judge_launch`]: `E` is the error type of the caller's registry check, which
/// [`LaunchError::Registry`] carries as the check returned it.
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

impl<E: std::error::Error + 'static> std::error::Error for LaunchError<E> {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Manifest(error) => error.source(),
            Self::Registry(error) => error.source(),
            Self::Fault(_) => None,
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
    registry(checked(&document, "profiles")).map_err(LaunchError::Registry)?;
    Ok((document, digest))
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
/// It reads the manifest at `manifest` once and calls `registry` once with its
/// `profiles`. A receipt, or a `hardware` of it, that is no object reads as an empty section. The
/// reasons come in this order: one for each of `profile`, `role`, `episode` and `revision` that the
/// section records otherwise than `expected` by Python's `!=`, a member the section omits reading
/// as null; one where the section's
/// `cases`, read as `cases or []`, give no entry or an entry whose `mappings` differs from the
/// expected facts, a non-object entry giving none; then, where the manifest declares no profile
/// named `expected.profile`, a reason naming it, and otherwise the reasons of [`judge_profile`] over
/// the one receipt under no revision. `receipt` and `expected` nest at most [`json::MAX_DEPTH`]
/// levels deep.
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
    let expected =
        shape::object(expected).map_err(|fault| shaped("the launched identity", &fault))?;
    let launched = |name: &str| member(expected, "the launched identity", name);
    let section = section(receipt);
    let mut reasons = Vec::new();
    for name in NAMED {
        let (recorded, expected) = (keyed(section, name), launched(name)?);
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
    let cases = keyed(section, "cases");
    let entries = if truthy(cases) {
        iterated(cases)
            .ok_or_else(|| shaped("the receipt's `cases`", &Fault::Iterated(kind(cases))))?
    } else {
        Cow::Owned(Vec::new())
    };
    let recorded: Vec<&Value> = entries
        .iter()
        .map(|entry| keyed(shape::object(entry).ok(), "mappings"))
        .collect();
    let mappings = launched("mappings")?;
    if recorded.is_empty() || recorded.iter().any(|facts| !equal(facts, mappings)) {
        reasons.push(text!(
            "the receipt records mappings ",
            listed(&recorded),
            ", not the launched ",
            repr(mappings)
        ));
    }
    let profile = launched("profile")?;
    let (name, declared) = match index_by(profiles(document), profile) {
        Ok(declared) => declared,
        Err(Fault::Absent(named)) => {
            reasons.push(text!("the manifest declares no profile ", named));
            return Ok(reasons);
        }
        Err(fault) => return Err(shaped("the launched `profile`", &fault)),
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

fn section(receipt: &Value) -> Option<&Object> {
    match receipt {
        Value::Object(receipt) => match receipt.get("hardware") {
            Some(Value::Object(section)) => Some(section),
            _ => None,
        },
        _ => None,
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
/// the manifest once, calls `registry` once with its `profiles`, reads each receipt within the
/// judge's budget of a receipt and decodes it as UTF-8 JSON in which no object names a member
/// twice, in the order of the paths, looks the
/// profile up, and calls `revision` where `--revision` is absent or
/// empty. It then judges the receipts with [`judge_profile`] under that revision. Where that judgment
/// leaves no reason, `judge` reads the files of each role's run beside its receipt, in the order of
/// the receipt paths, and the first defect of each receipt is a reason: a case's standard output or
/// standard error transcript that does not open as a regular file in the receipt's own directory; a
/// pair of transcripts that another case of the same judgment has claimed, by the identity of that
/// directory and the case's stem, as two receipts laid in one directory claim one pair where their
/// cases share a stem; a transcript that cannot be read, or the two transcripts of a case where
/// the `test result:` lines they print are not the case's `summary`, or where the role's closing
/// line stands in them and the case's `closed` is null, or where a line of one of them ends
/// with the words of a custody notice and the case records a kill, or where a witness the
/// manifest declares for the case stands in them another number of times than the case's
/// `witness_counts` records; an
/// `episode` that is no log's name by [`is_episode_name`](crate::hardware_lane::is_episode_name),
/// for which no log is opened; and an observer's log `../observer/<episode>.jsonl` from that
/// directory that cannot be read, holds no exit event of the case, holds one whose `status` is not
/// the recorded case's `exit`, or does not hold the exit event the case records under `end`, which
/// is null in a receipt of a role that ran with no observer directory; a case whose entry's
/// `mappings_unread`, the lane's word of a read behind the case that gave no digest, is not what
/// that exit event holds, the same value or no member in both; a case whose exit event holds
/// `mappings_changed`, the digest of that read where the lane found another than the one it read
/// ahead of the case; a case whose entry records, ahead of the case or behind it, another
/// digest than its exit event's `mappings_unchanged`, the one digest that both of the lane's
/// reads gave; a case whose entry records a digest ahead of the case and whose exit event
/// holds none of the lane's three members for its read behind the case, a
/// `mappings_unread` that is no text counting as none; a case whose exit event holds that
/// word, a text, beside its `mappings_unchanged` or beside a digest that the entry records
/// behind the case, whatever the entry records ahead of it; a case whose entry
/// records a kill in a role for which the manifest declares none; a case whose entry
/// records an event that the order judge reads, an observation, a kill or a readiness, that
/// is of another kind than its place in the entry or names another case, or that
/// the log does not hold, equal in every member, within the case's run; a case whose entry
/// records a kill whose run left a word, in the receipt's directory or in the case's start
/// event, its kill or its exit event, where one of those three events does not hold the
/// word of that directory, and a recorded kill whose directory cannot be looked up for that
/// word's file, by another error than the absence of an entry at its name;
/// and, for a case that is a
/// release by its declaration, whatever `mappings_after` it records, a log that does not hold the
/// start event the case
/// records under `start`, or the case's two observations of the released record, one of each name
/// with the recorded digest, the selection behind that start event and ahead of the release and
/// both ahead of that exit event and of every exit event of the case that equals it by value,
/// or transcripts of the case that do not print the line of each
/// of the two observations once with the recorded digest; and, behind a receipt's recorded cases,
/// a log that holds no event of kind `end` of the receipt's episode, profile and role, on a line
/// that a line feed ends, alone or behind a carriage return, where a lone carriage return ends
/// a line and completes no such event, behind the exit event its last case records, one that
/// does not hold
/// the recorded exit events in the receipt's order with no such `end` event between two of them
/// and no start event of the role there that equals no start event the receipt records and the
/// log holds,
/// one that does not hold, among its start events of a recorded case, the start event that case
/// records, be it null or absent,
/// one that holds the start event a case records behind the exit event that case records, or
/// such an `end` event, or a start event of the case that does not equal the recorded one,
/// between the two,
/// one that holds the start event a case records ahead of the exit event of the case the
/// receipt records before it,
/// one that holds a start event of the role between the last exit event and that `end` event,
/// one that gives one of these reasons of a recorded case's start event and exit event, or of
/// two recorded exit events, where each recorded event is taken at the first line that holds
/// an event equal to it by value, which can spell a number otherwise than the receipt's copy,
/// and a start event counts as the recorded one where it equals it by value, but for the
/// reason of the case recorded before,
/// one whose first such `end` event does not name that last exit event, by a `last_exit` that
/// is an integer equal to the integer `ordinal` of that exit event in the log,
/// one that holds under that ordinal another exit event of the role that does not equal that
/// exit event,
/// or one whose first such `end` event holds another `status` than the integer 0, the role's
/// code when the lane appends the event. Another run of the role that appends to that log at the
/// same time can take this credit from a whole run, and a
/// receipt given every event of another run as its own is not told from that run's, but for a
/// release among its cases. An `end`
/// event of a lane that wrote no `last_exit` names no exit event, so the receipt of such a
/// lane's whole run is refused.
/// Behind the role's end, a case that is a release by its declaration is held to its own run,
/// and each of these is a reason: transcripts of the case of which one prints the release's
/// line ahead of the selection's; a directory of the receipt that holds no word of the run, the
/// one line of its file `invocation`, which the lane writes there and, as the member
/// `invocation`, into each event the run appends to the log; a start event the case records, an
/// observation of the two in the log or an exit event the case records that does not hold that
/// word; and an entry that does not hold each of the two names once among the events the order
/// judge reads, its `observed`, its `killed` and its `ready`, under `observed` and equal in
/// every member, the ordinal among them, to the log's event. Where a receipt
/// records such a release, an event of one of the two names that an entry of the receipt
/// holds among those events, whichever case the entry records, is a reason as well where the
/// log does not hold it as an observation of that entry's case, equal in every member, or
/// where it does not hold that word; that reason is reported last of all, and only where the
/// judgment leaves no other, and behind it, in the same place, what the reads of an entry's
/// own events find of such an event. A release of a lane that
/// wrote no such word earns no credit: the judge refuses it by the file its directory lacks
/// where the receipt passes the earlier checks, and by one of those checks otherwise.
/// Behind the reads of every receipt, two
/// or more receipts whose files left no defect are held to one run, and each has at most one
/// more reason, which names its role: a case of its own whose recorded exit event holds no text
/// `host` or no `monotonic_ns` that is an integer of 64 unsigned bits, which the lane's observer
/// writes into every event; a case of its own whose recorded exit event reads its host's clock
/// ahead of the start event the case records, where that event holds the two members too and
/// names the same host, read from the receipt's copy of each of the two events against the
/// other and against every event of the log that equals the other by value, a reading
/// spelled otherwise among them, one of the two of these reasons that such a receipt
/// judged alone can have; a log
/// beside it that does not hold the exit event of a recorded case of one of those receipts, equal
/// in every member, by that event's role and case; or a log beside it that holds, for the
/// episode, profile, role and case of such a recorded event, another exit event that does not
/// equal it, or a start event that does not equal the one the case records, or an acknowledgement of that case
/// that does not equal the one the case records, as another attempt of the case
/// leaves them; or a log beside it that holds an `end` event of the episode, profile and role
/// of one of those receipts that does not equal the `end` event that receipt's role is held to
/// in its own log, as another attempt of the role leaves
/// its own, also one that the lane refused ahead of its first start, and as a peer's copy of
/// the log that ends the role with another status holds it; or a log beside it that does not
/// hold that `end` event behind the exit event that receipt records last; or a log beside it
/// that does not
/// hold an event that a recorded case of one of those receipts holds, its acknowledgement, its
/// start event or an event that the order judge reads, or that holds a recorded event whose
/// ordinal is no integer, or two recorded events under one ordinal or in
/// another order than that of their ordinals, the other reason that a receipt judged alone
/// can have, over the events it records itself. Those reasons come in the
/// order of the roles' names, whatever the order of the
/// receipt paths. No directory and no log's identity is compared, so the receipts of one run
/// credit under one artifacts directory and under two, each with the run's log beside it. A rerun
/// under the first run's episode whose roles append to the first run's log is not told apart
/// where the other attempt left no start and no exit event of a judged role and case, no
/// acknowledgement of such a case and no
/// `end` event of a judged role; a whole
/// pair whose log holds an exit event, a start event or an acknowledgement of such a case
/// that does not equal the
/// recorded one, or two `end` events of such a role that do not equal each other, is refused, so
/// a role whose refusal ahead of its first start left an `end` event and that started
/// again under the same episode earns no credit beside a peer's receipt; nor is a
/// log written or joined by hand told apart; and a receipt handed over beside a copy of the log
/// that does not hold another role's exit event, as a copy cut ahead of it or kept to its own
/// role's lines, is refused, though its run was whole. The rule holds the exit events the
/// receipts record to each log and does not show that a role's transcripts came from the run of
/// those events, so a receipt of another run that is given this run's start and exit events as
/// its own is not told apart by it; a release among that receipt's cases is refused ahead of
/// it, by the word of its run if otherwise admissible. Two runs whose recorded exit events equal
/// each other in every
/// member, as the same readings behind two boots of one host would give them, are told apart
/// only by start events or acknowledgements that differ, by `end` events that differ within one
/// log, or by a recorded event that a log does not hold or holds outside its case's run. A profile
/// that the receipts' own values
/// leave uncredited keeps the reasons of [`judge_profile`] alone.
///
/// `judge` writes one line to `out` and returns the corresponding exit code:
/// `<profile>: credited on platform row <row>` and 0, with the platform row the first receipt's
/// section records, or `None`; `<profile>: not credited: <reasons joined by "; ">` and 1; or
/// `rejected input: <sentence>` and 2, where the manifest cannot be read or is refused, `registry` or
/// `revision` fails, a receipt cannot be read or decoded, the manifest declares no such profile,
/// [`judge_profile`] returns a fault, or the credited or not credited line holds a surrogate, which
/// UTF-8 cannot encode. It writes its one line through [`say`], which escapes each code point of
/// U+0000 to U+001F, U+007F to U+009F, U+2028 and U+2029 as Python's `repr` does, so the answer is
/// one line whatever a name or a text in it holds. A usage fault writes the reader's usage and
/// refusal to `err`
/// and returns 2; `-h` writes the help to `out` and returns 0. The caller gives `registry` and
/// `revision` for the checkout at `top`. `judge` opens each receipt path of `args`, and the
/// `--manifest` path or `manifest_path(top)`, through any links. It reads the manifest whole, with
/// no bound, and each receipt within the judge's budget of a receipt, so the
/// caller passes paths whose files it trusts. It resolves each receipt's path once, ahead of the read
/// of its bytes, to the receipt's file behind every link: the receipt's own directory is the
/// directory that holds that file, whatever directory a link to it stands in. Where the path
/// resolves, a link on the receipt's own path or the working directory changed behind that read
/// moves no later read; where it does not resolve, the judge reads the spelling it was given. A
/// link at a transcript's or the log's name is followed when that file is opened. It reads each
/// transcript and each observer's log at the places that file's path, the receipt's
/// `episode` and the `id`s of its cases name, each within the judge's budget of its kind, and a
/// log or a transcript past its budget leaves the profile uncredited, as a receipt past its
/// budget is a rejected input; the caller
/// trusts the receipt's directory and the directory `observer` beside it as well: a receipt copied
/// beside another run's files is held to those files, and a pair of transcripts copied beside a
/// receipt that stands alone in its directory is credited where it prints what the receipt
/// records. A release is credited only where the events its receipt names in the log hold the
/// word of the run that its own directory holds: a writer who changes the log and that word
/// consistently with the receipt can pass.
///
/// # Errors
///
/// `judge` returns the error of a failed write or flush of `out` or `err`.
pub fn judge<E: fmt::Display, R: fmt::Display>(
    top: &Path,
    args: &[OsString],
    registry: impl FnOnce(&Value) -> Result<(), E>,
    revision: impl FnOnce() -> Result<String, R>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> io::Result<u8> {
    let reader = Reader::new(TOOL, USAGE, HELP, Prefixes::Select, &OPTIONS);
    let parsed = match reader.parse_known(args) {
        Parsed::Run((values, _)) => receipts(&reader, args).map(|receipts| (values, receipts)),
        Parsed::Help(help) => Parsed::Help(help),
        Parsed::Refused { code, text } => Parsed::Refused { code, text },
    };
    let (values, receipts) = match parsed {
        Parsed::Run(parsed) => parsed,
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
        Ok((_, line)) if line.to_str().is_none() => (
            2,
            Text::from("rejected input: the judgment's line holds a lone surrogate"),
        ),
        Ok(judged) => judged,
        Err(sentence) => (2, text!("rejected input: ", sentence)),
    };
    let mut out = out;
    say(&mut out, &line)?;
    out.flush()?;
    Ok(code)
}

/// `receipts` returns the receipt paths of `args`, which `reader` has parsed: the run of values that
/// opens at the first value no option takes, each argument behind the first `--` read as a value.
/// `receipts` skips that `--` where it stands ahead of the run or inside it. Once an option closes the
/// run, the first `--`, each later value that no option takes and each unknown option join one refusal
/// of unrecognized arguments, in the order of `args`.
fn receipts<'a>(reader: &Reader<'_>, args: &'a [OsString]) -> Parsed<Vec<&'a OsString>> {
    let (mut run, mut unknown) = (Vec::new(), Vec::new());
    let (mut ended, mut closed) = (false, false);
    let mut at = 0;
    while let Some(arg) = args.get(at) {
        at += 1;
        let reads = if ended {
            Reads::Value
        } else {
            match reader.reads(arg) {
                Ok(reads) => reads,
                Err(message) => return reader.refuse(message),
            }
        };
        match reads {
            Reads::End => {
                ended = true;
                if closed {
                    unknown.push(arg.clone());
                }
            }
            Reads::Value if closed => unknown.push(arg.clone()),
            Reads::Value => run.push(arg),
            Reads::Option => {
                closed |= !run.is_empty();
                let explicit = arg.as_bytes().contains(&b'=');
                let next = args.get(at).map(|next| reader.reads(next));
                if !explicit && matches!(next, Some(Ok(Reads::Value))) {
                    at += 1;
                }
            }
            Reads::Unknown => {
                closed |= !run.is_empty();
                unknown.push(arg.clone());
            }
        }
    }
    if unknown.is_empty() {
        Parsed::Run(run)
    } else {
        reader.refuse(unrecognized(&unknown))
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
    paths: &[&OsString],
    given: Option<Text>,
    registry: impl FnOnce(&Value) -> Result<(), E>,
    read_revision: impl FnOnce() -> Result<String, R>,
) -> Result<(u8, Text), Text> {
    let (document, digest) = judged_manifest(manifest, registry).map_err(|error| match error {
        LaunchError::Manifest(Error::System(error)) => text!(
            "the hardware manifest ",
            Text::from_os(manifest.as_os_str()).repr(),
            " cannot be read: ",
            error.to_string()
        ),
        LaunchError::Manifest(Error::Refused(sentence)) | LaunchError::Fault(sentence) => sentence,
        LaunchError::Manifest(error @ Error::NoNumber) => Text::from(error.to_string()),
        LaunchError::Registry(error) => Text::from(error.to_string()),
    })?;
    let (places, receipts): (Vec<PathBuf>, Vec<Value>) = paths
        .iter()
        .map(|path| read_receipt(path, run_files::RECEIPT_BYTES))
        .collect::<Result<Vec<_>, Text>>()?
        .into_iter()
        .unzip();
    let Some(declared) = profiles(&document).get_text(profile) else {
        return Err(text!("KeyError: ", profile.repr()));
    };
    let revision = match given {
        Some(given) => given,
        None => Text::from(read_revision().map_err(|error| Text::from(error.to_string()))?),
    };
    let mut reasons = judge_profile(
        checked(&document, "platforms"),
        profile,
        declared,
        &receipts,
        &digest,
        Some(&revision),
    )?;
    if reasons.is_empty() {
        let roles = keyed(shape::object(declared).ok(), "roles");
        let roles = shape::object(roles).ok();
        let mut judgment = run_files::Judgment::default();
        for (place, receipt) in places.iter().zip(&receipts) {
            reasons.extend(run_files::defect(
                place,
                section(receipt),
                roles,
                &mut judgment,
            ));
        }
        reasons.extend(judgment.apart());
        // An event of a release's name that the run did not log is the last reason of a
        // judgment: it stands only where every other check left none.
        if reasons.is_empty() {
            reasons.extend(judgment.unlogged());
        }
    }
    if !reasons.is_empty() {
        let reasons = Text::join("; ", &reasons);
        return Ok((1, text!(profile, ": not credited: ", reasons)));
    }
    let row = receipts.first().and_then(section).and_then(recorded_row);
    let row = row.cloned().unwrap_or_else(|| Text::from("None"));
    Ok((0, text!(profile, ": credited on platform row ", row)))
}

/// `read_receipt` resolves `path` once, opens the file at that place through the opener of the
/// run's other files, `regular` of `run_files`, which does not wait on a FIFO's writer and takes a
/// regular file alone, reads at most one byte past `most` of it with [`read_open`] and decodes its
/// bytes as strict UTF-8
/// holding one JSON document. It returns the place beside the document: the pure POSIX spelling of
/// `path`, made canonical, so that it names the receipt's file behind every link, or
/// that spelling as it stands where it does not resolve, as the path of no file and a pipe under
/// `/dev/fd` do not, so that no path this judge read before it resolved one is refused for the
/// resolution. A descriptor of a regular file under `/dev/fd` resolves to that file's own path
/// and is read and judged from there; a pipe there is no regular file and is refused. The bytes
/// are read through that place, and the caller reads the run's files from
/// it: where the path resolves, a link on the receipt's own path or the working directory changed
/// behind this call moves neither read. A link at a transcript's or the log's name is followed
/// when that file is opened. The text is decoded by the reader that refuses an object with a
/// member named twice, as each line of the log is. The sentence of a receipt that cannot be
/// read or decoded names `path`
/// as it was given, and so does the sentence of a receipt of more than `most` bytes, of which no
/// part is decoded.
fn read_receipt(path: &OsString, most: usize) -> Result<(PathBuf, Value), Text> {
    let named = Text::from_os(path).repr();
    let unread = |cause: String| text!("the receipt ", named, " cannot be read: ", cause);
    let spelled = PathBuf::from(OsString::from_vec(paths::pure_os(path.as_bytes())));
    let place = fs::canonicalize(&spelled).unwrap_or(spelled);
    let file = run_files::regular(&place).map_err(unread)?;
    let bytes = read_open(file, most, close).map_err(|error| unread(error.to_string()))?;
    if bytes.len() > most {
        let long = format!(" is longer than {most} bytes");
        return Err(text!("the receipt ", named, long));
    }
    let text = std::str::from_utf8(&bytes).map_err(|error| {
        text!(
            "the receipt ",
            named,
            " is not UTF-8 from byte ",
            error.valid_up_to()
        )
    })?;
    let receipt = json::parse_unique(text).map_err(|error| {
        text!(
            "the receipt ",
            named,
            " is no JSON document: ",
            error.to_string()
        )
    })?;
    Ok((place, receipt))
}

#[cfg(test)]
#[path = "judge_tests.rs"]
mod tests;
