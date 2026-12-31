//! The tool's words and its end: `write`, and the help. `write` refuses, in this order, the
//! command line and the output's path; then it reads the build record, each site file and each
//! laid file, selects the list, and writes the descriptor last, behind every refusal.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Read};
use std::path::Path;

use super::form::text;
use super::select::{Laid, Read as Site, selected};
use super::{NAME, bound, site};
use crate::host_stop::Disk;
use crate::text::escaped;
use crate::tools::build_record::outputs::{digest, regular};
use crate::tools::build_record::record;
use crate::tools::json_field::document::{Stop, finish};

pub const USAGE: &str = "usage: release-descriptor write --record RECORD --deployment FILE --laid HOST FILE --output NEW
       release-descriptor -h
Writes the stored descriptor of one release of default builds: its id, its target and its
whole list, one entry for each digest with every ground for which the entry stands. The
descriptor is written from one build record, which build-record write left of one build, from
the records of one deployment that serves no customer, and from the files laid on its hosts.
kestrike-inspect formats release reads the descriptor whole, and under --listed prints its
list alone, in the text that kestrike-inspect formats listed and formats compare take.

--deployment is given once for each site file, the deployment record and one host record for
each host it lists, and --laid once for each laid file, with the host it was laid on. --record
and --output are given once. The options stand in any order.

write runs these steps:
  1. It refuses a NEW that is no absolute path, that names no file or at which an entry
     stands.
  2. It reads RECORD and each site file as text of at most 8390656 bytes, computes the
     SHA-256 of each, and computes the SHA-256 of each laid file.
  3. It holds RECORD to the form of a build record, as kestrike-inspect formats built does,
     and each site file to its form below.
  4. It holds the deployment record to the build: customers=none, the revision of RECORD and
     a release id.
  5. It holds each laid file to the output of RECORD that has the file's last name, by the
     SHA-256 it computed. The target is the digest of kestrike-owner in RECORD, and one laid
     file or more has that name.
  6. It selects the list: the target; each digest that a listed host reports, a report that
     its record calls stale among them; and each digest that a listed host can start, for
     which a laid file of that host holds those bytes. A digest that several hosts ground has
     one entry with every ground. A digest that a record lists under ran= alone has no
     entry, and an output has none for printing a set.
  7. It takes each entry's set from RECORD alone: the print that RECORD binds to the entry's
     digest, which for kestrike-owner is the print of kestrike-inspect, named on the entry's
     line with both digests.
  8. It writes the text to a new file, NEW.writing, syncs that file, links it at NEW, a name
     at which no entry may stand, removes the first name, syncs the directory and prints
       release-descriptor-sha256=DIGEST path=NEW

A deployment record's lines, each ended by a line feed:
  deployment-record=1
  deployment=NAME
  customers=none
  revision=COMMIT
  release-id=NUMBER
  configuration-sha256=DIGEST
  policy=NUMBER
  color-order=COLOR,COLOR
  host=NAME
The four lines from release-id= to color-order= are each optional, in this order, and one
host= line or more closes the record. A host record's lines:
  host-record=1
  deployment=NAME
  host=NAME
  reported=DIGEST state=fresh
  startable=DIGEST
  ran=DIGEST
The reported= line is optional and its state is fresh or stale. The startable= lines stand
none, once or several times, and behind them the ran= lines, the builds that have run there.

The descriptor's lines, each ended by a line feed:
  release-descriptor=1
  id=NUMBER source=SOURCE
  target-sha256=DIGEST source=SOURCE
  configuration-sha256=DIGEST source=SOURCE
  policy=NUMBER source=SOURCE
  color-order=COLOR,COLOR source=SOURCE
  entries=COUNT
  five sentences, one a line, on what the descriptor does not show
  entry=DIGEST output=NAME printer=NAME set-printed-by=DIGEST source=SOURCE grounds=COUNT rows=COUNT
  ground=target source=SOURCE
  ground=reported host=NAME source=SOURCE
  ground=reported-stale host=NAME source=SOURCE
  ground=startable host=NAME source=SOURCE
  format-set=1
  executable-sha256=DIGEST
  family=NAME reads=LOW-HIGH writes=LOW-HIGH
  end-release-descriptor=1
A SOURCE is KIND:SHA256:LINE: the kind of the record a value was taken from, build-record,
deployment-record or host-record, the SHA-256 of its file and the line. A member of the three
behind the target that the deployment record does not state is written as its key and
source=none, with no value, and is never given a default. The target's entry stands first,
with the one ground=target; the others stand in the rising order of their digests. The color
order is the record's and is not sorted.

Exit 0: the descriptor is written. Exit 1, with one line that opens with refused: on standard
output for each cause, and no file: RECORD or a site file is not of its form; RECORD holds no
set for an output's digest, which leaves that digest with no bound set, or two sets of one
digest; RECORD names no kestrike-owner; other than one deployment record is given; the
deployment record does not state customers=none, states another revision than RECORD or
states no release id; a listed host has no host record, or a host record is of another
deployment, of a host the record does not list or of a host that has one already; a laid
file is of a host the record does not list, has a name that is no output of RECORD or holds
other bytes than that output; no laid file is named kestrike-owner; a host can start a digest
and no laid file of that host holds those bytes; or a selected digest is no output of RECORD.
Exit 2 with one line on standard error: other words than the two forms above, with this text;
a refused NEW; a file that is not read; or a descriptor that is not written and synced. Where
standard output or standard error refuses a line, the exit status is 120 in the place of the
status above.

A descriptor states what one run read. It does not show:
  - who wrote it. It holds no signature: a file of this form can be written by hand.
  - that a record is true of the deployment. The site files are read as they are given.
  - that a host runs what its record lists, or that a laid file is the file a host starts.
  - anything of a gate, a controller, a store or a send. The tool constructs none and
    reaches none, and the five sentences of each descriptor say so.
A run that ends at status 1, or at status 2 ahead of step 8, writes no file. The name NEW
stands only behind a whole write: step 8 syncs NEW.writing ahead of the link and the directory
behind the removal. A write that fails ends 2 and can leave NEW.writing.";

/// The most bytes of a build record or of a site file that the tool reads as text: the bound
/// of each file that `kestrike-inspect formats` reads, 4,097 format sets of 2 KiB each.
const LIMIT: u64 = 4097 * 2048;

/// What a command line names: the build record, each site file, each laid file with its host,
/// and the output. None for a command line outside the form.
struct Words<'a> {
    record: &'a OsStr,
    sites: Vec<&'a OsStr>,
    laid: Vec<(&'a str, &'a OsStr)>,
    output: &'a OsStr,
}

fn words(args: &[OsString]) -> Option<Words<'_>> {
    let (mut record, mut output) = (None, None);
    let (mut sites, mut laid) = (Vec::new(), Vec::new());
    let mut args = args.iter().map(OsString::as_os_str);
    while let Some(option) = args.next() {
        let value = args.next()?;
        match option.to_str()? {
            "--record" if record.is_none() => record = Some(value),
            "--output" if output.is_none() => output = Some(value),
            "--deployment" => sites.push(value),
            "--laid" => laid.push((value.to_str()?, args.next()?)),
            _ => return None,
        }
    }
    (!sites.is_empty()).then_some(Words {
        record: record?,
        sites,
        laid,
        output: output?,
    })
}

/// The path `given` names for the descriptor, where the run takes it: absolute, with a last
/// name, and with no entry at it.
///
/// # Errors
///
/// A sentence with the path and the cause for which it is refused.
fn output(given: &OsStr) -> Result<&Path, String> {
    let path = Path::new(given);
    let refused = |cause: &str| Err(format!("the output {} is refused: {cause}", path.display()));
    if !path.is_absolute() {
        return refused("the path is not absolute");
    }
    if path.file_name().is_none() {
        return refused("the path names no file");
    }
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(path),
        Err(error) => refused(&format!("the path is not read: {error}")),
        Ok(_) => refused("an entry stands at that path"),
    }
}

/// The text of the regular file at `path` with the SHA-256 of its bytes.
///
/// # Errors
///
/// A sentence with the path for a file that is not opened as a regular file, that is not read,
/// that holds more than [`LIMIT`] bytes or that is no UTF-8.
fn file(path: &OsStr) -> Result<(String, String), String> {
    let shown = Path::new(path).display();
    let mut text = String::new();
    let read =
        regular(Path::new(path)).and_then(|file| file.take(LIMIT + 1).read_to_string(&mut text));
    match read {
        Ok(_) if text.len() as u64 > LIMIT => Err(format!(
            "the file {shown} is not read: it holds more than {LIMIT} bytes"
        )),
        Ok(_) => {
            let summed = crate::guest_binder::sha256(text.as_bytes());
            let summed =
                summed.map_err(|error| format!("the file {shown} is not read: {error}"))?;
            Ok((text, summed))
        }
        Err(error) => Err(format!("the file {shown} is not read: {error}")),
    }
}

/// The run of `write` for the command line `words`: the line of the descriptor it wrote, or the
/// refusals' lines of inputs that it refused, behind which it wrote no file.
///
/// # Errors
///
/// The sentence of the first step that failed ahead of a judgment: the output's path, a file
/// that is not read, or the descriptor's write.
fn write(words: &Words<'_>) -> Result<Result<String, Vec<String>>, String> {
    let output = output(words.output)?;
    let shown = |path: &OsStr| Path::new(path).display().to_string();
    let (record_text, record_digest) = file(words.record)?;
    let mut sites = Vec::new();
    for path in &words.sites {
        let (text, digest) = file(path)?;
        sites.push((shown(path), digest, text));
    }
    let mut laid = Vec::new();
    for (host, path) in &words.laid {
        let summed = digest(Path::new(path))
            .map_err(|error| format!("the laid file {} is not read: {error}", shown(path)))?;
        let name = Path::new(path).file_name().and_then(OsStr::to_str);
        let name =
            name.ok_or_else(|| format!("the laid file {} has no last name of UTF-8", shown(path)))?;
        laid.push((*host, shown(path), name, summed));
    }
    let mut refusals = Vec::new();
    let bound = bound::read(&record_text).map_err(|sentence| {
        format!(
            "refused: the build record {}: {sentence}",
            shown(words.record)
        )
    });
    let mut read = Vec::new();
    for (path, digest, text) in &sites {
        match site::read(text) {
            Ok(site) => read.push(Site { path, digest, site }),
            Err(sentence) => refusals.push(format!("refused: the site file {path}: {sentence}")),
        }
    }
    let (revision, outputs) = match bound {
        Ok(bound) if refusals.is_empty() => bound,
        bound => {
            refusals.splice(0..0, bound.err());
            return Ok(Err(refusals));
        }
    };
    let laid: Vec<Laid<'_>> = laid
        .iter()
        .map(|(host, path, name, digest)| Laid {
            host,
            path,
            name,
            digest,
        })
        .collect();
    let descriptor = match selected(&record_digest, (revision, &outputs), &read, &laid) {
        Ok(descriptor) => descriptor,
        Err(lines) => return Ok(Err(lines)),
    };
    let digest = record::write(&Disk, output, &text(&descriptor)).map_err(|error| {
        format!(
            "the descriptor {} is not written and synced: {error}",
            output.display()
        )
    })?;
    Ok(Ok(format!(
        "release-descriptor-sha256={digest} path={}",
        output.display()
    )))
}

/// The standard output of `release-descriptor` for `args`: the line of a written descriptor
/// for `write`, and the help for `-h`. Each control character of a line is escaped.
///
/// # Errors
///
/// Exit 1 with the refusals' lines on standard output; exit 2 with one sentence for a run that
/// failed ahead of a judgment; and exit 2 with [`USAGE`] for other words.
pub fn answer(args: &[OsString]) -> Result<String, Stop> {
    match args {
        [word, rest @ ..] if word == "write" => {
            let words = words(rest).ok_or_else(|| Stop::exit(2, USAGE))?;
            match write(&words) {
                Ok(Ok(line)) => Ok(format!("{}\n", escaped(&line))),
                Ok(Err(lines)) => {
                    let lines: Vec<String> = lines.iter().map(|line| escaped(line)).collect();
                    Err(Stop::exit(1, "").after(lines.join("\n") + "\n"))
                }
                Err(fault) => Err(Stop {
                    code: 2,
                    stdout: String::new(),
                    stderr: escaped(&fault),
                    named: true,
                }),
            }
        }
        [word] if word == "-h" || word == "--help" => Ok(format!("{USAGE}\n")),
        _ => Err(Stop::exit(2, USAGE)),
    }
}

/// `run` answers `args`. The tool reads no file of the checkout at `top`.
pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    finish(NAME, || answer(args))
}
