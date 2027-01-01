//! [`census_judgment`] asks the tool `classify-atomics check` for the atomic-site census's
//! judgment of the catalog's shape-valid records against the declared inventory.
//!
//! The census starts the tool through [`Starts::run`] under [`CENSUS`], inside a
//! [`Terminations`] guard that the census acquires before creating its private input directory
//! and releases after attempting to remove the directory. It makes that directory under the
//! root its caller gives it, and reads no temporary directory of its own.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::num::NonZeroU32;
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use super::admit::{WORKFLOW, read_text};
use super::catalog::{Catalog, workflow_jobs};
use super::fault::Fault;
use super::placement::{LIBRARY_CRATE, Required};
use super::quint_cases::Runner;
use super::quint_declaration::QuintDeclaration;
use super::records::records_of;
use super::register::DESCRIPTORS;
use super::report::Refusal;
use super::shapes::check_shape;
use super::starts::{Ended, Limit, Starts};
use super::terminations::Terminations;
use super::values::{member, said};
use crate::classify_atomics::{Cited, Witness};
use crate::json::{self, Object, Text, Value};
use crate::plants::remove_made;
use crate::selector::{Lanes, qualified_lanes};
use crate::temp_dir::make_temp_dir;
use crate::text::text;

const TOOL: &str = "classify-atomics";

/// The command that `document` names in the crash sentences it writes itself; a crash of
/// [`Starts::run`] names the tool and its words.
const SHOWN: &str = "bash scripts/tool.sh classify-atomics check";

/// The bounds of one census: 60 seconds and a document of 1 MiB.
pub(super) const CENSUS: Limit = Limit::new(NonZeroU32::new(60).unwrap(), 1 << 20);

/// The names of the census's two staged files, each with its option's name and `.json`.
const INPUTS: [&str; 2] = ["catalog", "inventory"];

/// The files that one census staged, each by its name in the staging directory and held open. The
/// open file keeps the entry's inode its own, so an entry that stands at the name later is known for
/// the one made or for another's.
type Made = Vec<(String, File)>;

/// Removes what one census made: each staged file, by [`remove_made`] below the staging directory that
/// `held` holds open, wherever that directory has gone, and then the directory, where the entry at its path
/// is still the one held. Any other entry stays, and so does a directory that holds one. Between the look at a
/// name and its removal another hand can exchange it: a file's in this process's own
/// directory, and the directory's in the root that the caller gave.
fn unmade(directory: &Path, held: &File, made: &Made) -> io::Result<()> {
    for (name, file) in made {
        remove_made(held, name, file);
    }
    let (own, found) = (held.metadata()?, fs::symlink_metadata(directory)?);
    match (own.dev(), own.ino()) == (found.dev(), found.ino()) {
        true => fs::remove_dir(directory),
        false => Ok(()),
    }
}

impl Witness {
    /// `cited` hands `read` a reader of the tests that the records of `catalog` cite, in the
    /// checkout at `top`, whose declared inventory is `inventory`. The reader gives the text that
    /// the catalog's admission judges a control of the test against where the test names no expected
    /// panic text: the function's own text in
    /// the build of the record's lane, from the one place that [`Required::resolved`] gives the
    /// test, with its comments blank. It is empty for a test that nothing places, for one of a job
    /// that the workflow does not hold, for one that the inventory does not declare for the
    /// record's job and module or that it ignores there, for one that
    /// its target does not declare as a test and for one whose body holds a `cfg`.
    ///
    /// The method stands on the type that the census's judge takes, so the root of this module,
    /// an input of the measured targets, names no item for it.
    ///
    /// # Errors
    ///
    /// The faults of the read of the workflow file and of [`Required::read`]. The reader returns
    /// the words of a fault of the catalog's read of a test.
    pub(crate) fn cited<T>(
        top: &Path,
        catalog: &Value,
        inventory: &Value,
        read: impl FnOnce(&mut Cited<'_>) -> T,
    ) -> Result<T, Fault> {
        let jobs = workflow_jobs(&read_text(&top.join(WORKFLOW))?)?;
        let Lanes { fuzz, tests } = qualified_lanes(inventory);
        let required = Required::read(inventory, catalog, &fuzz, LIBRARY_CRATE)?;
        let quint = Runner::new(Starts::own(top));
        let declaration = QuintDeclaration::new(top);
        let mut held = Catalog::new(top, &quint, &declaration, inventory, &fuzz, &tests);
        Ok(read(&mut |test, job, module| {
            let Some((_, own)) = jobs.iter().find(|(name, _)| name == job) else {
                return Ok(String::new());
            };
            let runner = own.arch;
            let citable = held.citable(test, job, module);
            if !citable.map_err(|fault| fault.to_string())? {
                return Ok(String::new());
            }
            let resolved = required.resolved(test, job, module);
            let text = held.cited_text(test, job.to_str().unwrap_or_default(), resolved, runner);
            text.map_err(|fault| fault.to_string())
        }))
    }
}

fn crash(reason: String) -> Fault {
    Fault::new("Crash", reason)
}

/// `no_room` is the crash of a parse of the tool's output that the allocator refused a
/// reservation, a fault of [`Fault::no_room`].
fn no_room(unfit: json::Unfit) -> Fault {
    let room = format!("{SHOWN} printed an output whose read found no room: {unfit}");
    Fault::no_room("Crash", room)
}

/// `admitted` is the catalog `classify-atomics` reads: each record [`check_shape`] passes, whole,
/// since a placement asks the same check of it.
fn admitted(catalog: &Value, fuzz: &[Text]) -> Result<Value, Fault> {
    let records = records_of(catalog)?;
    let kept = records
        .iter()
        .filter(|record| check_shape(record, fuzz).is_none());
    let mut catalog = Object::new();
    catalog.insert("records", Value::Array(kept.cloned().collect()));
    Ok(Value::Object(catalog))
}

fn refusals_match(document: &Object, code: u8) -> bool {
    let lists = ["refusals", "reported"]
        .iter()
        .all(|key| matches!(document.get(key), Some(Value::Array(_))));
    let refused =
        matches!(document.get("refusals"), Some(Value::Array(items)) if !items.is_empty());
    (code == 0 || code == 1) && lists && (code == 1) == refused
}

/// `staged` writes `catalog` and `inventory` as JSON into the new files `catalog.json` and
/// `inventory.json` of `directory` and starts `classify-atomics check --catalog=FILE
/// --inventory=FILE` through `starts` under [`CENSUS`]. The files are made below `held`, the open
/// `directory`, where they are removed, and the classifier reads them by the directory's path. Each
/// path stands in its option's own word, so the classifier reads a path that begins with `-` as the
/// option's value. Each file that it creates goes to `made`, also where the write behind it fails.
pub(super) fn staged(
    starts: &Starts,
    directory: &Path,
    held: &File,
    catalog: &Value,
    inventory: &Value,
    made: &mut Made,
) -> Result<Ended, Fault> {
    let below = Path::new(DESCRIPTORS).join(held.as_raw_fd().to_string());
    let mut words = vec![OsString::from("check")];
    for (name, value) in INPUTS.into_iter().zip([catalog, inventory]) {
        let file_name = format!("{name}.json");
        let path = directory.join(&file_name);
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(below.join(&file_name))
            .map_err(|error| Fault::system(&path, &error))?;
        made.push((file_name, file));
        let (_, file) = made.last_mut().expect("the file was just pushed");
        file.write_all(json::line(value).as_bytes())
            .map_err(|error| Fault::system(&path, &error))?;
        let mut word = OsString::from(format!("--{name}="));
        word.push(path);
        words.push(word);
    }
    Ok(starts.run(TOOL, &words, CENSUS, &[])?)
}

/// `document` installs a [`Terminations`] guard, makes a private directory under `root`,
/// runs [`staged`] on it, attempts to remove the files of [`Made`] below the directory that it
/// holds open and then the directory, ignoring a removal's error, and ends the guard. A directory
/// that cannot be opened is not held, so its removal goes by its path alone, which takes an empty
/// directory and nothing else. A signal the
/// guard recorded ends the start, and the guard hands the signal on after the removal attempt.
/// `document` accepts a JSON object with `refusals` and `reported` arrays when exit 0
/// accompanies an empty `refusals` array or exit 1 accompanies a nonempty one. A parse of the
/// tool's output that finds no room is the crash `<the command> printed an output whose read
/// found no room: <n> more bytes do not fit in memory`: such a read says nothing of what the
/// tool printed, so it is no document of another form.
fn document(
    starts: &Starts,
    root: &Path,
    catalog: &Value,
    inventory: &Value,
) -> Result<Object, Fault> {
    let terminations =
        Terminations::install().map_err(|error| crash(format!("{SHOWN} cannot start: {error}")))?;
    let ran = make_temp_dir(&format!("{TOOL}-"), root)
        .map_err(|error| crash(format!("{SHOWN} cannot start: {error}")))
        .and_then(|directory| {
            let held = File::open(&directory).map_err(|error| {
                let _ = fs::remove_dir(&directory);
                Fault::system(&directory, &error)
            })?;
            let mut made = Made::new();
            let ran = staged(starts, &directory, &held, catalog, inventory, &mut made);
            let _ = unmade(&directory, &held, &made);
            ran
        });
    let handed = terminations.end();
    handed.map_err(|error| crash(format!("{SHOWN} cannot be followed: {error}")))?;
    let ended = ran?;
    let code = ended.code();
    let parsed = match std::str::from_utf8(ended.stdout()) {
        Ok(out) => json::try_parse(out).map_err(no_room)?.ok(),
        Err(_) => None,
    };
    let errors = String::from_utf8_lossy(ended.stderr());
    let last = errors.lines().last().unwrap_or_default();
    match parsed {
        Some(Value::Object(document)) if refusals_match(&document, code) => Ok(document),
        Some(Value::Object(document)) if code == 2 => match document.get("error") {
            Some(Value::String(error)) => Err(crash(format!("{SHOWN} exited 2: {error}"))),
            _ => Err(crash(format!("{SHOWN} exited {code}: {last}"))),
        },
        _ => Err(crash(format!("{SHOWN} exited {code}: {last}"))),
    }
}

/// `census_judgment` is [`judged`] with the tool started from the image this process runs.
pub(super) fn census_judgment(
    top: &Path,
    root: &Path,
    catalog: &Value,
    inventory: &Value,
    fuzz: &[Text],
) -> Result<(Vec<Refusal>, Value), Fault> {
    judged(&Starts::own(top), root, catalog, inventory, fuzz)
}

/// `judged` returns each census refusal under the code `census`, recorded by its
/// surface with the reason `<code>: <reason>`, and the needs-kernel obligations the census
/// reports. It stages the census's two input files in a new directory under `root` and makes
/// no file elsewhere: the records of `catalog` that [`admitted`] keeps and `inventory`, the
/// committed one, which the classifier declares over them.
///
/// # Errors
///
/// `judged` returns a `Crash` fault for each crash of [`Starts::run`], for a guard or a private
/// directory that cannot be made, for a parse of the tool's output that finds no room, and for
/// a tool that exits outside 0 or 1 or prints anything
/// but a JSON object whose `refusals` and `reported` are arrays, `refusals` nonempty exactly at
/// exit 1. It returns the system's fault for an input file that cannot be written, and a
/// `KeyError` fault for a refusal that lacks `surface`, `code` or `reason`.
pub(super) fn judged(
    starts: &Starts,
    root: &Path,
    catalog: &Value,
    inventory: &Value,
    fuzz: &[Text],
) -> Result<(Vec<Refusal>, Value), Fault> {
    let document = document(starts, root, &admitted(catalog, fuzz)?, inventory)?;
    let mut refusals = Vec::new();
    if let Some(Value::Array(found)) = document.get("refusals") {
        for refusal in found {
            let reason = text!(
                said(member(refusal, "code")?),
                ": ",
                said(member(refusal, "reason")?)
            );
            refusals.push(Refusal {
                code: "census",
                record: member(refusal, "surface")?.clone(),
                reason,
            });
        }
    }
    let reported = document.get("reported").cloned().unwrap_or(Value::Null);
    Ok((refusals, reported))
}
