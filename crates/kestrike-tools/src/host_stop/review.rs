//! The checks `restore` makes of the marks a run left: a reviewed record tied to its abort by the
//! SHA-256 of `abort.json`'s bytes and by the steps digest that ends the abort's detail, and a
//! `stopped.json` tied to its request by holding `stop.json`'s value whole.

use std::borrow::Cow;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use super::checked::{number_at, object, object_at, text_at};
use super::constants::{STEPS_LINE, STEPS_PREFIX, STEPS_TAIL};
use super::forms::{Departure, matches, steps_tail};
use super::inputs::{NUL, read_bytes};
use super::number::Number;
use super::operator::abspath;
use super::words::sentence;
use crate::gameday::{Names, REQUEST, Refusal, Scalar, Schema, conform, layout, need, parsed};
use crate::json::{Object, Value, line};
use crate::paths::{resolve, within};
use crate::plants::files::strerror;
use crate::python::hexdigest;
use crate::text::Text;

/// The operator's reviewed record of an abort.
const REVIEWED: Schema = Schema::Object(&[
    ("abort_sha256", Schema::scalar(Scalar::Digest)),
    ("steps", Schema::scalar(Scalar::Name)),
    ("reviewer", Schema::scalar(Scalar::Name)),
    ("time", Schema::scalar(Scalar::Time)),
]);

const REVIEWER_OPEN: &str = "<the reviewer's name>";

/// Linux counts the terminating NUL byte in `PATH_MAX`.
const PATH_BYTES: usize = libc::PATH_MAX as usize - 1;

#[derive(Clone, Copy)]
enum Mark<'a> {
    Named(&'a Path),
    Loaded(&'a [u8]),
}

impl Mark<'_> {
    fn bytes(&self, what: &str, limit: u64) -> Result<Cow<'_, [u8]>, Refusal> {
        match self {
            Self::Named(path) => read_bytes(path, &Text::from(what), limit).map(Cow::Owned),
            Self::Loaded(bytes) => Ok(Cow::Borrowed(bytes)),
        }
    }
}

/// A stop request as `stop.json` holds it, checked against the judge's request schema.
#[derive(Clone, Debug)]
pub struct Request {
    value: Value,
}

impl Request {
    /// `checked` is the request `value` once it has the judge's request schema; `what` names it in
    /// the refusal.
    ///
    /// # Errors
    ///
    /// The refusal of `conform` for a value off the schema.
    pub fn checked(value: &Value, what: &Text) -> Result<Self, Refusal> {
        conform(value, &REQUEST, what, &Names::new())?;
        Ok(Self {
            value: value.clone(),
        })
    }

    /// The request's value, as `stop.json` holds it.
    pub fn value(&self) -> &Value {
        &self.value
    }

    pub fn instance(&self) -> &Text {
        text_at(object(&self.value), "instance")
    }

    pub fn identity(&self) -> &Text {
        text_at(object(&self.value), "identity")
    }

    pub fn time(&self) -> Number {
        number_at(object(&self.value), "time")
    }
}

/// `check_reviewed` returns the SHA-256 digest of the record at `reviewed`, the abort time, and the
/// [`Departure`] derived from the abort's `detail`. The
/// record lies outside `evidence` in both forms [`kept_outside`] compares, its path as written and
/// as resolved with its links, and names the bytes of the
/// abort mark at `abort_path` and the steps whose digest ends that mark's detail, at a time from the
/// abort's to `now`; the abort is dated no earlier than `stop`, the stop mark it closes. Each file is
/// read at most `limit` bytes.
///
/// # Errors
///
/// The first refusal in this order: no `reviewed`; a path with a NUL byte or one that cannot be resolved; a record inside
/// the evidence directory; each read of the record, then of `abort.json`; the record off its schema;
/// a reviewer equal to the form's placeholder;
/// the abort off the judge's layout; a guardrail named without cause `guardrail` or none with it;
/// another abort's digest; a detail that does not end with a steps digest; other steps; an abort dated
/// before the stop; a record dated before the abort or after `now`.
pub fn check_reviewed(
    reviewed: Option<&Path>,
    abort_path: &Path,
    evidence: &Path,
    steps: &str,
    now: Number,
    stop: &Request,
    limit: u64,
) -> Result<(String, Number, Departure), Refusal> {
    let abort = Mark::Named(abort_path);
    reviewed_abort(reviewed, abort, evidence, steps, now, stop, limit)
}

/// `check_reviewed_loaded` applies the checks of [`check_reviewed`] using the `abort.json` bytes
/// supplied in `abort`.
pub fn check_reviewed_loaded(
    reviewed: Option<&Path>,
    abort: &[u8],
    evidence: &Path,
    steps: &str,
    now: Number,
    stop: &Request,
    limit: u64,
) -> Result<(String, Number, Departure), Refusal> {
    let abort = Mark::Loaded(abort);
    reviewed_abort(reviewed, abort, evidence, steps, now, stop, limit)
}

fn reviewed_abort(
    reviewed: Option<&Path>,
    abort: Mark<'_>,
    evidence: &Path,
    steps: &str,
    now: Number,
    stop: &Request,
    limit: u64,
) -> Result<(String, Number, Departure), Refusal> {
    let Some(reviewed) = reviewed else {
        return Err(Refusal::new(unreviewed(abort, steps, stop, limit)));
    };
    kept_outside(evidence, &[(reviewed, "the reviewed record")])?;
    let raw = read_bytes(reviewed, &Text::from("the reviewed record"), limit)?;
    let abort_raw = abort.bytes("abort.json", limit)?;
    let record = parsed(&raw, &Text::from("the reviewed record"))?;
    conform(
        &record,
        &REVIEWED,
        &Text::from("the reviewed record"),
        &Names::new(),
    )?;
    need(
        text_at(object(&record), "reviewer").strip() != REVIEWER_OPEN,
        || {
            sentence!(
                "the reviewed record's reviewer is the form's placeholder ",
                REVIEWER_OPEN,
                ": fill in the reviewer's name"
            )
        },
    )?;
    let abort = abort_mark(&abort_raw)?;
    let (record, abort) = (object(&record), object(&abort));
    need(
        *text_at(record, "abort_sha256") == hexdigest(&abort_raw).as_str(),
        || sentence!("the reviewed record names another abort"),
    )?;
    let tail = steps_end(abort)?;
    let steps = text_at(record, "steps")
        .to_str()
        .expect("a name has a UTF-8 form");
    need(tail == steps_tail(steps).as_str(), || {
        sentence!(
            "the reviewed record names steps other than those the aborted run printed: restore \
             compares the record's steps with the text that run printed behind \"",
            STEPS_LINE,
            "\", whose SHA-256 ends injection/abort.json's detail"
        )
    })?;
    let (aborted, reviewed_at) = (closes(abort, stop)?, number_at(record, "time"));
    need(reviewed_at >= aborted, || {
        sentence!("the reviewed record is dated before the abort it reviews")
    })?;
    need(reviewed_at <= now, || {
        sentence!(
            "the reviewed record is dated ",
            reviewed_at,
            ", after restore's start ",
            now
        )
    })?;
    let left = Departure::of(text_at(abort, "detail"));
    Ok((hexdigest(&raw), aborted, left))
}

fn abort_mark(raw: &[u8]) -> Result<Value, Refusal> {
    let name = Text::from("injection/abort.json");
    let abort = parsed(raw, &name)?;
    let (schema, _) = layout("injection/abort.json").expect("the layout holds abort.json");
    conform(&abort, schema, &name, &Names::new())?;
    let mark = object(&abort);
    let guardrail =
        matches!(mark.get("cause"), Some(Value::String(cause)) if *cause == "guardrail");
    need(
        guardrail == (mark.get("guardrail") != Some(&Value::Null)),
        || {
            sentence!(
                "injection/abort.json names a guardrail without cause guardrail, or none with it, which \
             the judge refuses"
            )
        },
    )?;
    Ok(abort)
}

fn steps_end(abort: &Object) -> Result<Text, Refusal> {
    let detail = match abort.get("detail") {
        Some(Value::String(detail)) => detail,
        _ => &Text::new(),
    };
    let tail = last(detail, STEPS_PREFIX.len() + 64);
    need(matches(&STEPS_TAIL, &tail), || {
        sentence!(
            "injection/abort.json's detail does not end with the digest of the restoration steps its \
             run printed, so no review can be compared with it"
        )
    })?;
    Ok(tail)
}

fn closes(abort: &Object, stop: &Request) -> Result<Number, Refusal> {
    let aborted = number_at(abort, "time");
    need(aborted >= stop.time(), || {
        sentence!("injection/abort.json is dated before the stop it would close")
    })?;
    Ok(aborted)
}

fn unreviewed(abort: Mark<'_>, steps: &str, stop: &Request, limit: u64) -> Text {
    const NEEDS: &str = "an abort stands: restore needs --reviewed, the operator's record that GD-2's \
                         restoration steps were done";
    let read = abort.bytes("abort.json", limit).and_then(|raw| {
        let abort = abort_mark(&raw)?;
        let abort = object(&abort);
        let tail = steps_end(abort)?;
        Ok((hexdigest(&raw), tail, closes(abort, stop)?))
    });
    let (digest, tail, aborted) = match read {
        Ok(read) => read,
        Err(refusal) => {
            return sentence!(
                NEEDS,
                "; restore prints no form of that record, since ",
                refusal.message()
            );
        }
    };
    let (copied, steps) = if tail == steps_tail(steps).as_str() {
        ("", line(&Value::String(Text::from(steps))))
    } else {
        (
            " and its steps copied whole, line breaks included, from the text the aborted run \
             printed, since the catalog holds other steps now",
            format!("<the text that run printed behind \"{STEPS_LINE}\", as a JSON string>"),
        )
    };
    sentence!(
        NEEDS,
        ": a file kept outside the evidence directory that holds, with its reviewer and its time \
         filled in",
        copied,
        ", {\"abort_sha256\": \"",
        digest,
        "\", \"steps\": ",
        steps,
        ", \"reviewer\": \"",
        REVIEWER_OPEN,
        "\", \"time\": <the POSIX second the steps were \
         done, from the abort's time ",
        aborted,
        " to the start of the restore that reads this record>}"
    )
}

/// `check_stopped` is the time of the `stopped.json` at `stopped_path`, read at most `limit` bytes: a
/// report of `stop`'s instance stopped for exactly the request `stop` holds, read at or after that
/// request's time and no later than `now`.
///
/// # Errors
///
/// Each read of the file; the mark off the judge's layout; a mark of another instance, state or
/// request, or read before the request; a mark read after `now`.
pub fn check_stopped(
    stopped_path: &Path,
    stop: &Request,
    now: Number,
    reader: &str,
    limit: u64,
) -> Result<Number, Refusal> {
    let name = Text::from("injection/stopped.json");
    check_stopped_loaded(&read_bytes(stopped_path, &name, limit)?, stop, now, reader)
}

/// `check_stopped_loaded` applies the checks of [`check_stopped`] to `stopped`, the bytes of a
/// `stopped.json`.
///
/// # Errors
///
/// `check_stopped_loaded` can return any error that [`check_stopped`] can return after reading
/// `stopped.json`.
pub fn check_stopped_loaded(
    stopped: &[u8],
    stop: &Request,
    now: Number,
    reader: &str,
) -> Result<Number, Refusal> {
    let name = Text::from("injection/stopped.json");
    let stopped = parsed(stopped, &name)?;
    let (schema, _) = layout("injection/stopped.json").expect("the layout holds stopped.json");
    conform(&stopped, schema, &name, &Names::new())?;
    let stopped = object(&stopped);
    let at = number_at(stopped, "time");
    let shows = text_at(stopped, "instance") == stop.instance()
        && *text_at(stopped, "state") == "stopped"
        && same_request(object_at(stopped, "request"), stop)
        && at >= stop.time();
    need(shows, || {
        sentence!(
            "injection/stopped.json shows no stop of injection/stop.json's request read at or after it"
        )
    })?;
    need(at <= now, || {
        sentence!(
            "injection/stopped.json is dated ",
            at,
            ", after ",
            reader,
            "'s start ",
            now
        )
    })?;
    Ok(at)
}

/// Whether a request of the judge's schema equals `stop` as Python compares them: the same instance
/// and identity, and times of one value whatever their kinds.
fn same_request(one: &Object, stop: &Request) -> bool {
    text_at(one, "instance") == stop.instance()
        && text_at(one, "identity") == stop.identity()
        && number_at(one, "time") == stop.time()
}

pub fn kept_outside(evidence: &Path, files: &[(&Path, &str)]) -> Result<(), Refusal> {
    let root = resolved(evidence, "the evidence directory")?;
    let named = spelled(evidence)?;
    for (path, what) in files {
        let reached = resolved(path, what)?;
        let written = spelled(path)?;
        let inside =
            reached.starts_with(&root) || written.starts_with(&root) || written.starts_with(&named);
        need(!inside, || {
            sentence!(
                *what,
                " lies inside the evidence directory, where the judge admits no file outside its \
                 layout; keep it outside"
            )
        })?;
        from_outside(path, what, [&root, &named])?;
        need(!leads_through(path, [&root, &named])?, || {
            sentence!(
                *what,
                " is named by a path that leads through an entry of the evidence directory, \
                 where the judge admits no entry outside its layout; name it by a path that \
                 stays outside, and remove that entry where the judge's layout does not hold it"
            )
        })?;
    }
    Ok(())
}

/// `leads_through` returns `Ok(true)` when a proper prefix of `path`, cut at a slash and made
/// absolute and normalized by its text, names an entry below one of `tops`.
fn leads_through(path: &Path, tops: [&Path; 2]) -> Result<bool, Refusal> {
    let bytes = path.as_os_str().as_bytes();
    let working = (!bytes.starts_with(b"/")).then_some(0);
    let slashes = (1..bytes.len()).filter(|at| bytes[*at] == b'/');
    for at in working.into_iter().chain(slashes) {
        let prefix = spelled(Path::new(OsStr::from_bytes(&bytes[..at])))?;
        if tops
            .iter()
            .any(|top| prefix != *top && prefix.starts_with(top))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `package_placed` returns `Ok(())` for a `package` whose path as written names `package.json`
/// directly under `evidence`, and for one written outside `evidence` whose links lead to that
/// file. Both cases require `leads_through` to return `Ok(false)` for the path as written.
///
/// # Errors
///
/// `package_placed` propagates path errors and placement refusals from [`kept_outside`]. Both
/// `resolved` and [`kept_outside`] label `package` as `the package` in diagnostics.
pub fn package_placed(evidence: &Path, package: &Path) -> Result<(), Refusal> {
    let what = "the package";
    let root = resolved(evidence, "the evidence directory")?;
    let named = spelled(evidence)?;
    let (reached, written) = (resolved(package, what)?, spelled(package)?);
    let copy = |path: &Path| {
        [&root, &named]
            .iter()
            .any(|top| path == top.join("package.json"))
    };
    let within = written.starts_with(&root) || written.starts_with(&named);
    let through = leads_through(package, [&root, &named])?;
    let copied = copy(&written) || (!within && copy(&reached));
    if copied && !through {
        return Ok(());
    }
    if copied {
        from_outside(package, what, [&root, &named])?;
    }
    kept_outside(evidence, &[(package, what)])
}

fn from_outside(path: &Path, what: &str, tops: [&Path; 2]) -> Result<(), Refusal> {
    let relative = !path.as_os_str().as_bytes().starts_with(b"/");
    let below = relative && leads_through(Path::new(""), tops)?;
    need(!below, || {
        sentence!(
            what,
            " is named by a relative path, and the working directory lies below the evidence \
             directory; name it by an absolute path, or run the command from a directory outside \
             the evidence directory"
        )
    })
}

fn spelled(path: &Path) -> Result<PathBuf, Refusal> {
    let absolute = abspath(path.as_os_str().as_bytes())?;
    Ok(PathBuf::from(OsString::from_vec(absolute)))
}

/// `resolved` follows the links of `path` and returns it absolute. For a path with a NUL byte it
/// returns `<what> has a path no file can have: <reason>` before any lookup.
fn resolved(path: &Path, what: &str) -> Result<PathBuf, Refusal> {
    let bytes = path.as_os_str().as_bytes();
    if bytes.contains(&0) {
        return Err(Refusal::new(sentence!(
            what,
            " has a path no file can have: ",
            NUL
        )));
    }
    if bytes.len() > PATH_BYTES {
        return Err(Refusal::new(sentence!(
            what,
            " has a path of ",
            bytes.len().to_string(),
            " bytes, and the system opens a path of at most ",
            PATH_BYTES.to_string(),
            " bytes"
        )));
    }
    // With `/` as its root, `within` refuses only a path it cannot follow.
    if within(Path::new("/"), path).is_err() {
        return Err(Refusal::new(sentence!(
            what,
            " cannot be resolved: the lookup of a component on its way fails for another cause \
             than a missing entry, or the working directory of a relative path cannot be read, so \
             where the path leads is unknown; a directory that may not be searched fails so, and \
             so do links that lead past the ",
            PATH_BYTES.to_string(),
            " bytes of one lookup"
        )));
    }
    resolve(path)
        .map_err(|error| Refusal::new(sentence!(what, " cannot be resolved: ", strerror(&error))))
}

/// The last `count` code points of `text`, or all of them when it holds fewer.
fn last(text: &Text, count: usize) -> Text {
    let skipped = text.len().saturating_sub(count);
    Text::from_code_points(text.code_points().skip(skipped))
        .expect("code points of a text form a text")
}
