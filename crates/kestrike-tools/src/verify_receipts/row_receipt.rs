//! The receipt of a row's run: its outcome, its `key`, which is equal across two runs of one
//! build of the verifier that judge one row at one commit in one mode with one outcome and one
//! detail, its `run`, which differs by design, and the one place a run writes it.
//!
//! Invariants: a `key` holds the judge's words, the tool with the verifier's source digest and
//! the digests of the row's statement file and mutant target, and no time, host, evidence path
//! or absolute path. A `run` names the judged commit, says whether the judged lane run was a
//! stored one or the command's own from a clean tree, or that none was judged, and holds the
//! SHA-256 of the lane receipt
//! that the judgment read: two receipts with one such digest rest on one saved lane receipt,
//! or on two that are equal byte for byte. Two digests are no proof of two lane runs: a saved
//! receipt that is written again in another form, which the judgment takes as the same receipt,
//! has another digest. The word and the digest stand in `run` and not in the `key`, which
//! stays equal across two runs of one row at one commit with one outcome and detail; the commit
//! has no member of its own there and stands in the detail of a credited row and of a surviving
//! mutant alone. Whoever takes two receipts as two runs compares the commits and the digests of
//! `run`, and takes the lane runs themselves from their evidence. A receipt's place lies outside the checkout, its Git directories and the
//! lane's evidence, which the run tells by what they are beside the names that lead to them:
//! no closed directory's resolved name opens the place's, and neither the place, its directory
//! nor a directory above it up to the root has the device and
//! the inode of one of those closed directories, so a second mount of a closed tree under
//! another name, which shows the tree's own device and inode as a bind mount does, holds no
//! receipt. An identity has three answers: it is read, no entry stands there, or the read
//! fails. An entry that does not stand, as a place that holds no file yet or a closed
//! directory that was not made, is passed over; a read that fails says nothing of what holds
//! the place, so the run ends there as a fault of the system that names the path, ahead of
//! every removal and every write. The place lies in a directory that the caller alone controls: no directory in which the
//! resolution of the supplied path looks a name up, and none from the root to the receipt's
//! own, is one that another user owns or can write, as the run's start reads them. The run
//! holds the receipt's directory open from that reading to the write. It removes an earlier
//! file and writes the receipt by the file's name in the open directory, with no link followed
//! at the name and no write bit for the group or for others, and a receipt stands only where,
//! ahead of the write and behind it, the held directory and the supplied path both still
//! resolve to the directory that the placement checked: a directory that was moved, with a
//! link to it left at its old name, takes no receipt, and neither does a place that one of
//! the closed directories, resolved again at the write, has come to hold. A run that ends without a receipt leaves no file at a place it
//! took, and a place it refuses is left as it stood.
//! NOT KEPT: a receipt's directory that lets no entry be removed once the receipt stands at
//! its name; the run ends as its refusal, which says that the entry at the receipt's name
//! was not removed, with the path as the run was given it; case
//! `a_receipt_that_cannot_be_removed_again_is_said_with_the_path_as_given`.
//!
//! Limits: the receipt is written in a directory of the run's own inside the receipt's
//! directory, `.receipt-` and eight letters, and moved to its name from there; a run that the
//! system kills during the write leaves that directory behind. The place is read ahead of the
//! write and once behind it, and is not held between those readings or behind them: a
//! directory that is moved and put back between two readings is not seen, and where the
//! supplied path leads behind the last one is the caller's own matter. The placement judges
//! the place ahead of its open of the receipt's directory, so a directory that comes to stand
//! at that name between the judgment and the open is the one the run holds and clears. A closed directory is
//! told by its resolved name and by its own device and inode, and by the identity of no
//! directory below it. A second mount of a directory below a closed one
//! shows the identity of that lower directory, which the run does not read, and a mount that
//! gives a closed tree a device of its own, as a second network mount of one export or a
//! stacking file system can, shows another identity than the tree's: a place under either is
//! taken.

use std::ffi::OsStr;
use std::fs::{self, OpenOptions, Permissions};
use std::io;
use std::ops::Deref;
use std::os::fd::OwnedFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use super::fault::Fault;
use super::pointer_sides::through;
use super::report::TOOL;
use super::shared::system;
use crate::json::{self, Object, Text, Value};
use crate::ownership::{PathError, shared_directories, traversed};
use crate::paths::realpath;
use crate::temp_dir::make_temp_dir;
use crate::{hit_gate, judges};

/// `refusal` is the fault of a request the command refuses, which leaves no receipt.
pub(super) fn refusal(reason: impl Into<Text>) -> Fault {
    Fault::new("Refusal", reason)
}

/// `failed_write` is the refusal of [`hit_gate::write_receipt`] for the file at `path`, with
/// `subject` in the place of the words `--output <path>`, by which that writer names the file: no
/// caller of this command gave it such an option.
pub(super) fn failed_write(refused: &hit_gate::Refusal, path: &Path, subject: &str) -> Fault {
    let output = format!("--output {}", Text::from_os(path.as_os_str()).repr());
    refusal(refused.sentence().to_string().replacen(&output, subject, 1))
}

/// What a run says of its row. Each outcome has one exit code and one word of a receipt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    /// The lane judged the selection and no refusal stands, or the mutant survived.
    Credited = 0,
    /// A test or a control of the selection has no `ok` outcome, or the row's own check
    /// rejected the mutant with the row's expected text.
    Mismatch = 1,
    /// The run gave no verdict on the row. It leaves no receipt.
    Failure = 2,
    /// The run stopped ahead of a verdict.
    Incomplete = 3,
}

impl Outcome {
    pub(super) const fn exit(self) -> u8 {
        self as u8
    }

    pub(super) const fn word(self) -> &'static str {
        match self {
            Self::Credited => "credited",
            Self::Mismatch => "mismatch",
            Self::Failure => "tool-failure",
            Self::Incomplete => "incomplete",
        }
    }
}

/// Whether `text` names a place outside the tree: one of its words opens with `/` and holds a
/// character behind it, as in `/tmp/x`, `"/home"`, `//host` and `/@cache/run.txt`. A word is
/// cut at white space and at the marks that stand around a path in a message: quotes,
/// brackets, `=`, `,`, `;` and `:`, so the `//host` of a URL is such a word. A `/` inside a
/// word, as in `crates/kestrike` and `tests/c++/x.rs`, is part of a relative path, and a `/`
/// that stands alone names nothing.
pub(super) fn absolute(text: &str) -> bool {
    let cut = |c: char| c.is_whitespace() || "\"'`()[]{}<>=,;:".contains(c);
    text.split(cut)
        .any(|word| word.len() > 1 && word.starts_with('/'))
}

/// `directory` is the directory of a receipt's path as the command's words name it: the path
/// without its last name, and `.` for a path of one name.
fn directory(receipt: &Path) -> &Path {
    let parent = receipt.parent().filter(|parent| *parent != Path::new(""));
    parent.unwrap_or_else(|| Path::new("."))
}

/// The reading of an entry's identity, its device and its inode, by a path whose links are
/// followed: [`identity`] for the command, and a reading of their own for the cases, which
/// cannot mount a directory a second time.
pub(super) type Identity = fn(&Path) -> std::io::Result<(u64, u64)>;

/// `identity` is the device and the inode of the entry that `path` leads to.
pub(super) fn identity(path: &Path) -> std::io::Result<(u64, u64)> {
    fs::metadata(path).map(|found| (found.dev(), found.ino()))
}

/// `told` is the identity, by `read`, of the entry that `at` leads to, in its three answers:
/// `Some` where it was read, `None` where no entry stands there, and the fault of the
/// system's error with `named`, the path by which a report names the entry, for every other
/// failure of the read. A read that failed says nothing of the entry, so it is neither answer.
fn told(at: &Path, named: &Path, read: Identity) -> Result<Option<(u64, u64)>, Fault> {
    match read(at) {
        Ok(identity) => Ok(Some(identity)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(Fault::system(named, &error)),
    }
}

/// `above` is the identity, by `read`, of `place`, of its directory and of each directory above
/// it up to the root: what a closed directory is told by, whatever name leads to it. An entry
/// that does not stand, as a place where no file stands yet, has none.
///
/// # Errors
///
/// A read that fails though an entry stands there, by [`told`].
fn above(place: &Path, read: Identity) -> Result<Vec<(u64, u64)>, Fault> {
    let told = |at| told(at, at, read).transpose();
    place.ancestors().filter_map(told).collect()
}

/// `holds` says whether the directory `inside` holds a place with the identities `above`: its
/// own identity, by `read`, is one of them. It compares no name, so a closed directory that a
/// second mount shows under another name holds the places below that name as well. The
/// callers give it a closed directory's resolved name: a name that no reading takes, as the
/// empty path by which the library's entry names the checkout, is then read as the directory
/// it resolves to. A directory that does not stand holds nothing by its identity; its
/// resolved name, which the callers compare beside it, still does.
///
/// # Errors
///
/// A read that fails though an entry stands there, by [`told`].
fn holds(inside: &Path, above: &[(u64, u64)], read: Identity) -> Result<bool, Fault> {
    Ok(told(inside, inside, read)?.is_some_and(|inside| above.contains(&inside)))
}

/// `holder` is the directory of `closed` that holds `place` at the time of the call, as the
/// name it is given by and the name that one resolves to: the first whose resolved name opens
/// the place's, and with none such the first that [`holds`] it by its identity. Every name is
/// compared ahead of the first identity, so a place under a closed directory's own name is
/// told whatever can be read.
///
/// # Errors
///
/// A closed directory's name does not resolve; or an identity of the place's side or of a
/// closed directory cannot be read though an entry stands there, by [`told`].
fn holder<'a>(
    place: &Path,
    closed: &'a [PathBuf],
    read: Identity,
) -> Result<Option<(&'a Path, PathBuf)>, Fault> {
    let mut resolved = Vec::with_capacity(closed.len());
    for inside in closed {
        let at = realpath(inside).map_err(|error| Fault::system(inside, &error))?;
        if place.starts_with(&at) {
            return Ok(Some((inside, at)));
        }
        resolved.push((inside.as_path(), at));
    }
    let above = above(place, read)?;
    for (inside, at) in resolved {
        if holds(&at, &above, read)? {
            return Ok(Some((inside, at)));
        }
    }
    Ok(None)
}

/// The close of a refusal behind which no receipt of the run stands at the receipt's name.
const NO_RECEIPT: &str = ", so the run leaves no receipt";

/// A receipt's place that a run took: the receipt's path, by which a report names it, the path
/// as the command's words name it, the receipt's directory as the placement resolved and
/// checked it, and that directory, open since the place's check.
/// The run reaches the receipt's name through that open directory alone, so a path that
/// changes behind the check leads no removal and no write elsewhere.
#[derive(Debug)]
pub(super) struct Place {
    path: PathBuf,
    supplied: PathBuf,
    parent: PathBuf,
    /// The directories that hold no receipt, by the names under which the placement read them.
    closed: Vec<PathBuf>,
    /// The reading of identities that the placement told the closed directories by.
    read: Identity,
    held: OwnedFd,
}

impl Deref for Place {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.path
    }
}

impl Place {
    /// `entry` is the path of `name` in the held directory, with no walk from the root.
    fn entry(&self, name: &OsStr) -> PathBuf {
        through(&self.held, name)
    }

    /// `file` is the path of the receipt's own name in the held directory.
    fn file(&self) -> PathBuf {
        self.entry(self.path.file_name().unwrap_or_default())
    }

    /// `led` holds where the receipt's directory still stands at the place that the placement
    /// checked. The directory that the words name is the held directory, one device and one
    /// inode, and both resolve to the checked directory: the held one by the path under which
    /// the system holds it now, and the words' one with each link followed. A held directory
    /// that was moved, into the checkout among other places, with a link to it left at its
    /// old name, is one inode by the words and stands elsewhere, so it is none; a directory
    /// at whose name no entry stands is none.
    ///
    /// # Errors
    ///
    /// An identity that cannot be read though an entry stands there, by [`told`], or a name
    /// that does not resolve: the fault names the held directory as the placement checked it,
    /// and the words' one as the words name it.
    fn led(&self) -> Result<bool, Fault> {
        let (held, words) = (self.entry(OsStr::new(".")), directory(&self.supplied));
        let mut one = None;
        for (at, named) in [(held.as_path(), self.parent.as_path()), (words, words)] {
            let Some(identity) = told(at, named, self.read)? else {
                return Ok(false);
            };
            let stands = realpath(at).map_err(|error| Fault::system(named, &error))?;
            if stands != self.parent || one.is_some_and(|one| one != identity) {
                return Ok(false);
            }
            one = Some(identity);
        }
        Ok(true)
    }

    /// The refusal of a place that [`Place::led`] no longer holds.
    fn moved(&self) -> Fault {
        let shown = self.supplied.display();
        refusal(format!(
            "--receipt {shown} names a place that moved during the run: its directory no longer stands where the run checked it, or the path no longer leads there{NO_RECEIPT}"
        ))
    }

    /// `enclosed` refuses a place that lies, at the time of the call, inside one of the closed
    /// directories, each resolved again from the name under which the placement read it: its
    /// resolved name opens the place's, or the identity of the directory at that resolved
    /// name is one above the place, as [`holds`] tells it. A name that came to lead, behind the placement, to
    /// a directory that holds the receipt's place makes the receipt a file of the tree, of a
    /// Git directory or of the evidence.
    ///
    /// # Errors
    ///
    /// A closed directory holds the place, where the refusal names it; or the faults of
    /// [`holder`], a closed name that no longer resolves among them, behind which nothing is
    /// known of what holds the place.
    fn enclosed(&self) -> Result<(), Fault> {
        match holder(&self.path, &self.closed, self.read)? {
            None => Ok(()),
            Some((inside, _)) => {
                let (shown, inside) = (self.supplied.display(), inside.display());
                Err(refusal(format!(
                    "--receipt {shown} lies inside {inside} at the run's end: a receipt is written outside the tree, its Git directories and the lane's evidence{NO_RECEIPT}"
                )))
            }
        }
    }

    /// `kept` is the end of a run that `fault` ended behind its staging and whose removal of
    /// the entry at the receipt's name failed by `error`: the fault's class and its reason,
    /// without the words that the run leaves no receipt, and that the entry was not removed,
    /// with the path as the run was given it. The held directory need not stand at that path
    /// by then, so the words say where the path led at the run's start.
    fn kept(&self, fault: &Fault, error: &io::Error) -> Fault {
        let reason = fault.reason().to_string();
        let reason = reason.strip_suffix(NO_RECEIPT).unwrap_or(&reason);
        let given = Text::from_os(self.supplied.as_os_str()).repr();
        let failed = system(error, None);
        Fault::new(
            fault.class(),
            format!(
                "{reason}; the entry at the receipt's name was not removed ({failed}), so an entry can stand where --receipt {given} led at the run's start"
            ),
        )
    }

    /// `cleared` removes a regular file that stands under the receipt's name in the held
    /// directory, so that behind the run a file of that name is the run's own receipt.
    ///
    /// # Errors
    ///
    /// An entry that is no regular file stands there: a link, a directory, a FIFO, a socket or
    /// a device, which is left as it stood; or the removal fails.
    fn cleared(&self) -> Result<(), Fault> {
        let entry = self.file();
        let found = match fs::symlink_metadata(&entry) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            found => found.map_err(|error| Fault::system(&self.path, &error))?,
        };
        if !found.file_type().is_file() {
            let shown = self.supplied.display();
            return Err(refusal(format!(
                "--receipt {shown} names an entry that is no regular file, which a run does not remove"
            )));
        }
        match fs::remove_file(&entry) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                Err(Fault::system(&self.path, &error))
            }
            _ => Ok(()),
        }
    }
}

/// `placed` resolves the path of a receipt to write, opens its directory and removes a regular
/// file that stands there, so that behind the run a file at the place is the run's own receipt.
///
/// # Errors
///
/// The path names no file in a directory that stands, as the system reaches it by the path as
/// it is given, so that no `..` behind a name that does not stand resolves to another place;
/// its last component, read of the path's bytes as they are given, is empty, `.` or `..`, a
/// spelling the system opens as a directory alone and which names no file to remove;
/// its place lies inside one of
/// `closed`, the checkout's top, its Git directories and the lane's evidence, where a closed
/// directory's resolved name opens the place's or its device and its inode are those of the
/// place, of its directory or of a directory above it, as [`holds`] tells it, so that a
/// place below a closed directory under another name, as a second mount gives it, is refused
/// as one under its own; an identity of the place's side, of a closed directory or of the
/// receipt's directory cannot be read though an entry stands there, which is a fault of the
/// system with the path, by [`told`]; another user
/// owns or can write the place's directory or a directory above it, by
/// [`shared_directories`] over the resolved directory, the rule the command holds its
/// temporary directory to, which holds for a place under a plain `/tmp`, or a directory in
/// which the resolution of the supplied path looks a name up, by [`traversed`], where such a
/// user can put a link that leads to a directory of the caller's; the directory cannot be
/// opened, or the supplied path leads to another by then; or an entry that
/// is no regular file stands there, by [`Place::cleared`]. A
/// refused path is not removed.
pub(super) fn placed(receipt: &Path, closed: &[PathBuf]) -> Result<Place, Fault> {
    placed_by(receipt, closed, &shared_directories, identity)
}

/// `placed_by` is [`placed`] with `shared` in the place of [`shared_directories`]: the reading
/// of the directories, from a directory up to the root, that another user owns or
/// can write. It is asked of the resolved directory first and then of each directory the
/// supplied path's resolution passes. `read` stands in the place of [`identity`]: the reading
/// by which the closed directories and the receipt's directory are told, here and at the
/// run's end.
///
/// # Errors
///
/// The refusals of [`placed`], and a `shared` that fails. A closed directory that `read`
/// cannot read holds a place by its resolved name alone. A place under no closed name ends
/// the placement as the fault of that read, by [`told`].
pub(super) fn placed_by(
    receipt: &Path,
    closed: &[PathBuf],
    shared: &dyn Fn(&Path) -> Result<Vec<PathBuf>, PathError>,
    read: Identity,
) -> Result<Place, Fault> {
    let shown = receipt.display();
    let unplaced = || refusal(format!("--receipt {shown} names no file in a directory"));
    let spelled = receipt.as_os_str().as_encoded_bytes();
    let last = spelled
        .rsplit(|byte| *byte == b'/')
        .next()
        .unwrap_or_default();
    if matches!(last, b"" | b"." | b"..") {
        return Err(unplaced());
    }
    let given = directory(receipt);
    if !given.is_dir() {
        return Err(unplaced());
    }
    let parent = realpath(given).map_err(|_| unplaced())?;
    let place = parent.join(receipt.file_name().ok_or_else(unplaced)?);
    if !parent.is_dir() {
        return Err(unplaced());
    }
    if let Some((_, inside)) = holder(&place, closed, read)? {
        let inside = inside.display();
        return Err(refusal(format!(
            "--receipt {shown} lies inside {inside}: a receipt is written outside the tree, its Git directories and the lane's evidence"
        )));
    }
    let unread = |unread: PathError| Fault::system(unread.path(), unread.error());
    let supplied = std::path::absolute(receipt).map_err(|_| unplaced())?;
    let passed = traversed(&supplied).map_err(unread)?;
    for directory in [&parent].into_iter().chain(&passed) {
        if let Some(directory) = shared(directory).map_err(unread)?.first() {
            let directory = directory.display();
            return Err(refusal(format!(
                "--receipt {shown} names a file under {directory}, which another user owns or can write, and so can put another entry in the place of the receipt or of a directory above it; name a file in a directory only you control"
            )));
        }
    }
    let mut opening = OpenOptions::new();
    opening
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW);
    let held = opening
        .open(&parent)
        .map_err(|error| Fault::system(&parent, &error))?;
    let place = Place {
        path: place,
        supplied: receipt.to_path_buf(),
        parent,
        closed: closed.to_vec(),
        read,
        held: held.into(),
    };
    if !place.led()? {
        return Err(unplaced());
    }
    place.cleared()?;
    Ok(place)
}

fn string(text: &str) -> Value {
    Value::String(Text::from(text))
}

fn object<const N: usize>(members: [(&str, Value); N]) -> Value {
    let mut object = Object::new();
    for (name, value) in members {
        object.insert(name, value);
    }
    Value::Object(object)
}

/// `keyed` refuses a row's id or a detail line that holds an absolute path, which a second run
/// of the row would hold under another name, so that no `key` and no report of a verdict
/// holds one. The caller asks it of each outcome that leaves a receipt; a tool failure's
/// detail ends at the refusal's code and holds no word of a lane's run.
pub(super) fn keyed(row: &str, detail: &str) -> Result<(), Fault> {
    match [row, detail].into_iter().find(|text| absolute(text)) {
        None => Ok(()),
        Some(text) => Err(refusal(format!(
            "no receipt's key holds an absolute path, as this text does: {text}"
        ))),
    }
}

/// What a receipt holds beside the tool: the members of its `key` and of its `run`. The
/// `command` is the judge's words, `inputs` the digest of each of the row's two files by its
/// path below the top, `started` a UTC stamp and `commit` the judged commit. `evidence` is
/// `stored` or `clean-tree`, the report's word for the lane run that was judged, or `none` where a
/// signal ended the run ahead of that judgment, and
/// `lane_receipt` the SHA-256 of the lane's saved receipt as the judgment read it, `None` where
/// it read none. The caller holds
/// `row` and `detail` to [`keyed`].
pub(super) struct Receipt<'a> {
    pub row: &'a str,
    pub mode: &'a str,
    pub command: &'a [&'a str],
    pub inputs: &'a [(&'a str, String)],
    pub outcome: Outcome,
    pub detail: &'a str,
    pub started: &'a str,
    pub seconds: f64,
    pub commit: &'a str,
    pub evidence: &'a str,
    pub lane_receipt: Option<&'a str>,
}

/// `written` writes `receipt` at `place`: one JSON object of `key` and `run`, indented by two
/// spaces, and a line feed. The `key` holds the row's id, the mode, the judge's words as
/// `command`, the inputs, the tool with the verifier's source digest and the outcome with its
/// detail line; the `run` holds the start, the seconds, the commit, the word of the judged
/// lane run as `evidence` and the digest of its saved receipt as `lane_receipt_sha256`, `null`
/// where the judgment read none.
///
/// Every step is reached through the place's held directory. The shared writer of receipts
/// writes the file in a directory of the run's own that `written` makes there, and `written`
/// moves it from there to the receipt's name, with no link followed at that name. The place
/// is read by [`Place::led`] ahead of the clearing, so that a directory that moved during the
/// run is neither cleared nor written in, and once more behind the move: a receipt stands
/// only where the held directory and the supplied path both still resolve to the directory
/// that the placement checked, and where no closed directory, resolved again by
/// [`Place::enclosed`], has come to hold the place.
///
/// # Errors
///
/// An entry that is no regular file stands at the name, by [`Place::cleared`]; the file cannot
/// be written or moved, where the refusal names `--receipt` and the step that failed; or the
/// held directory no longer stands where the placement checked it, or the supplied path no
/// longer leads there, where the refusal names the place as
/// moved during the run; or a closed directory, resolved again by [`Place::enclosed`], has
/// come to hold the place, where the refusal names that directory; or what holds the place
/// cannot be told, by the faults of [`Place::led`] and of [`holder`]. Each leaves no receipt in the held directory, and none of them
/// writes where the supplied path leads by then. Where the removal of the entry at the
/// receipt's name fails, the error is [`Place::kept`]'s, which says so.
pub(super) fn written(place: &Place, receipt: &Receipt<'_>) -> Result<(), Fault> {
    let digest = judges::digest("verify_receipts").expect("the build hashes the verifier");
    let tool = [
        ("name", string(TOOL)),
        ("version", Value::Null),
        ("sha256", string(digest)),
    ];
    let mut digests = Object::new();
    for (path, digest) in receipt.inputs {
        digests.insert(*path, string(digest));
    }
    let command = receipt.command.iter().map(|word| string(word));
    let key = object([
        ("row", string(receipt.row)),
        ("mode", string(receipt.mode)),
        ("command", Value::Array(command.collect())),
        ("inputs", Value::Object(digests)),
        ("tool", object(tool)),
        ("outcome", string(receipt.outcome.word())),
        ("detail", string(receipt.detail)),
    ]);
    let run = [
        ("started", string(receipt.started)),
        ("seconds", Value::Float(receipt.seconds)),
        ("commit", string(receipt.commit)),
        ("evidence", string(receipt.evidence)),
        (
            "lane_receipt_sha256",
            receipt.lane_receipt.map_or(Value::Null, string),
        ),
    ];
    let text = json::indented_in_order(&object([("key", key), ("run", object(run))])) + "\n";
    let named = |path: &Path| Text::from_os(path.as_os_str()).repr();
    let unwritten = |step: &str, error: &dyn std::fmt::Display| {
        let place = named(&place.path);
        refusal(format!("--receipt {place} is not written: {step}: {error}"))
    };
    if !place.led()? {
        return Err(place.moved());
    }
    place.enclosed()?;
    place.cleared()?;
    let stage = make_temp_dir(".receipt-", &place.entry(OsStr::new(".")))
        .map_err(|error| unwritten("the staging directory", &error))?;
    let staged = stage.join(place.path.file_name().unwrap_or_default());
    let moved = hit_gate::write_receipt(&staged, &text)
        .map_err(|refused| {
            let place = format!("--receipt {}", named(&place.path));
            failed_write(&refused, &staged, &place)
        })
        .and_then(|()| {
            // The shared writer leaves the mode 0666 less the mask. A receipt keeps no write
            // bit for the group or for others, whatever the mask leaves.
            let capped = fs::metadata(&staged).and_then(|found| {
                let mode = found.permissions().mode() & 0o644;
                fs::set_permissions(&staged, Permissions::from_mode(mode))
            });
            capped.map_err(|error| unwritten("the mode", &error))
        })
        .and_then(|()| {
            let moved = fs::rename(&staged, place.file());
            moved.map_err(|error| unwritten("the move to its name", &error))
        });
    let emptied = fs::remove_dir_all(&stage);
    let emptied = emptied.map_err(|error| unwritten("the staging directory's removal", &error));
    let ended = moved.and(emptied).and_then(|()| match place.led()? {
        true => place.enclosed(),
        false => Err(place.moved()),
    });
    let Err(fault) = ended else {
        return Ok(());
    };
    match fs::remove_file(place.file()) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(place.kept(&fault, &error)),
        _ => Err(fault),
    }
}
