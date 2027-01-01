//! The tool `probe-fence` records the probe of one fence of the chaos contract.
//!
//! ```sh
//! bash scripts/tool.sh probe-fence chaos/ledger.json <fence-id>
//! ```
//!
//! The tool reads the fence's row from the ledger of the checkout it is started from and removes
//! the fence's receipt, `chaos/receipts/fences/<fence-id>.json` under the checkout's top. The
//! ledger it is given is that checkout's own: its last name is `ledger.json` and its directory
//! resolves to the `chaos` directory of the top's resolved form, and the tool reads the file at
//! that place. The row is the one row of the ledger's list of fences that holds the fence's id.
//! Ahead of the removal, and again ahead of the write, the tool holds the receipt's directory to
//! its place: under `chaos/receipts/` of the top, with no link on the way down to it. Ahead of
//! the write it also holds the directory at that place to the one its first judgment opened, by
//! device and inode. The removal and the write take the receipt by its name, so a link put on
//! the way between a judgment and its act is followed, and the removal is synced through the
//! directory that judgment opened, so that a crash of the host does not bring the earlier
//! receipt back on storage that honors a directory's sync.
//!
//! Behind the removal the tool starts the row's `probe.identity` and its `probe.command`,
//! in that order. Each string is split into words by `split` of the crate's module `shell`,
//! whose text states its rules for blanks, quotations and backslashes, with nothing in a word
//! expanded. The tool splits both strings, encodes each word and prepares each start's search
//! for its program ahead of the removal: a string that ends inside a quotation or behind a
//! backslash that escapes nothing, a word that holds a surrogate no byte encodes or a NUL,
//! a first word that is empty and a bare first word of more bytes than the system's limit of a
//! name can never start, so each ends the tool there. So does, for a bare first word, a search
//! path that the start's search refuses: one that holds an entry as long as the system's limit
//! of a path ahead of its last. An empty word behind the first is an argument like another. A
//! string's words are started by `execve` alone, with no shell, in the checkout's top, with the
//! tool's own environment and standard input. A command's output is its standard output with its
//! standard error behind it, read as UTF-8 with U+FFFD in the place of each malformed sequence
//! and cut to its first 4,000 code points. A command that the tool does not see end within
//! 120 seconds of its start ends the tool, which stops the command it started and no process
//! below it, but for a command whose stop under the tool's trace the capture has read, which
//! it leaves as it is; the tool ends once the kernel has ended the command it stops, since the
//! shared capture's wait behind its kill has no bound. A command that ends in time and leaves a
//! process that holds its output open ends the tool so as well, at 120 seconds, with the line
//! `it ran past 120 seconds`, exit 2 and no receipt. The tool keeps the first 16,000 bytes of
//! each of a command's two streams, four bytes, the longest encoding of a code point, for each
//! code point a receipt keeps, and reads what a stream holds behind them to the stream's end
//! without keeping it: the first 4,000 code points of an output of any length read from the
//! kept bytes as from the whole, and a command that writes on costs the tool no further memory.
//! The tool judges the 120 seconds by the time at which the shared capture saw the command's
//! end, the latest of its readings behind the end of each stream and behind the command's exit,
//! and reads no clock of its own behind the capture's return. The tool takes the shared
//! capture's reading of a command's end as it is:
//! a command that makes the tool its tracer and stops reads as ended, with a status that holds
//! no exit code. It ends the tool with exit 2 and no receipt, at once where it closed both
//! streams and at 120 seconds where it holds one open, and the tool leaves that child alive,
//! since the capture skips its kill once it holds a status; the kernel takes the child from
//! the tool's trace at the tool's end. No row of the ledger starts such a command.
//!
//! The tool writes a receipt only for a refused probe, one that exited with another status
//! than 0 and whose output, cut as above, holds the row's `probe.expect`: the receipt's own
//! text is what the contract's validator reads a refusal from. A command whose end gives no
//! exit status, one that a signal ended or that stopped under the tool's trace, is no refusal
//! and no identity: it ends the tool with exit 2 and no receipt, the identity command and the
//! probe alike, and its line holds the signal's number where the capture gave the command's
//! status in time. Every other ending behind the removal leaves the fence with no receipt,
//! a failed write apart, so a receipt the tool wrote records its row's two strings as the tool
//! started them and a refusal. An ending ahead of the removal starts no command and leaves
//! an earlier receipt as it stands: words, an id, a ledger or a row the tool cannot read,
//! a ledger that is not the checkout's own or whose place cannot be resolved, a fence the
//! ledger does not hold or holds more than once, a string of the row of a kind named above,
//! signal handlers the tool cannot install, a start with SIGCHLD ignored, a receipts' directory
//! that is absent or that stands outside its place or behind a link, a signal that the tool's
//! read ahead of the removal finds, and a receipt the tool cannot remove. The judgment of the
//! receipts' directory comes a second time, ahead of the write: where the directory was moved,
//! replaced by another directory or put behind a link while the commands ran, the tool ends there
//! with exit 2, behind both commands, with the earlier receipt gone and none written. The tool
//! compares no receipt with a row: whether a stored receipt is stale is the validator's judgment.
//!
//! The tool records SIGINT, SIGTERM and SIGHUP through the handlers of the crate's module
//! `process`, which it installs ahead of its first thread and which leave a signal that was
//! ignored at the tool's start ignored. Four reads of the record can end the tool: ahead of
//! the removal, ahead of each command's start, while a command runs and ahead of the write. A
//! signal that one of the four finds ends the tool with 128 plus the signal's number, one line
//! that names the place of that read and no receipt written: where the read ahead of the removal
//! finds it the earlier receipt stands as it was, and behind that read the fence has none. The
//! wait of the tool's line looks at the record as well, and a signal that it finds changes no
//! exit. A signal recorded between a read and the act behind it takes effect at the next read,
//! so the removal or a command's start can stand behind it. An ending that the tool reaches
//! ahead of a read keeps its own exit, such as an exit 2 ahead of the removal that the tool
//! finds before its first read, and the capture's own error, of its look at the command or
//! of its kill, which stands ahead of the signal and can leave that command running. While
//! a command runs, the tool first stops that command, and no process below it, and ends once
//! the kernel has ended it; a command whose stop under the tool's trace the capture has read
//! it leaves as it is, at a signal as at the deadline, since the capture skips its kill once
//! it holds a status. A signal that arrives behind the last of the four reads ends nothing:
//! the write goes on, and the tool ends as the write ends, with exit 0 behind the receipt.
//!
//! The tool writes its one line in slices of at most 512 bytes, each behind a wait until the
//! stream can take a write. A signal the tool has recorded ends that wait, so a stream that
//! takes nothing, such as a pipe that another writer filled and nobody reads, does not hold the
//! tool behind its last command: the tool drops the line, or what is left of it, and ends with
//! the exit it had. That is the 128 plus the signal's number of an ending at a signal, and the
//! 0, 1 or 2 of an ending the signal came behind. The line of a usage error stands ahead of
//! the handlers, where a signal takes the action the tool was started with. The wait has the
//! two limits of `writable` of the crate's module `stream`. On Linux a pipe reports room only
//! once a whole buffer slot is free, so the tool can wait where a blocking write of its slice
//! would have gone through: a pipe whose slots are all in use and whose last page has room,
//! with a reader that takes nothing, such as a pipe of one page that holds a short line. That
//! wait ends when the reader takes a page or a signal is recorded. And a stream that reported
//! room and that another writer then filled holds the slice's write until its reader takes bytes.
//!
//! A receipt holds the fence's id, the two strings, the identity's output with the white space at
//! its ends stripped, the probe's output and exit status, the time of the write and `refused`,
//! with sorted keys, two spaces a level and one line feed at its end. The text goes whole into a
//! new file beside the receipt's path, which takes that path once the file is synced.
//!
//! The tool runs the strings of its checkout's own ledger and writes under that checkout; the
//! chaos guide's step names that ledger. One run of the tool at a time records a fence:
//! `replace_file`, which puts the receipt in place, takes one caller at a time for a path.
//!
//! The tool exits 0 behind a written receipt, with one line on standard output. It exits 1
//! for a probe that was not refused, and 2 for a run on another system than Linux, a start
//! where SIGXFSZ cannot be caught, words it cannot read, an id of another form than the
//! ledger's ids, a ledger that is not the checkout's own, a ledger or a row it cannot read,
//! a fence the ledger does not hold or holds more than once, a string of the row of a kind
//! named above, signal handlers it cannot install, a start with SIGCHLD ignored, a receipts'
//! directory out of its place or replaced while the commands ran, a receipt it cannot remove
//! or write, a removal it cannot sync, a command that does not start, that it does not see end
//! within 120 seconds or whose end gives no exit status, and an identity command that fails
//! or prints nothing, which ends the tool ahead of the probe. It exits 128 plus the signal's
//! number for a SIGINT, SIGTERM or SIGHUP that one of those four reads found. Each of those exits
//! writes one line on standard error, which a recorded signal drops where the line's stream has
//! no room. The line of exit 1 holds the probe's output, and the line of an identity command
//! that fails or prints nothing the identity's, each cut as a receipt keeps it and written as
//! `Text::repr` of the crate's module `text` writes a text, with each line end as its escape,
//! so that the line stays one line. Each line the tool builds then passes through `escaped`
//! of that module ahead of its line feed, which writes each code point that ends a line or
//! that does not print as its escape: an id that ends in a line feed, which the ledger's form
//! of an id admits, a path and an error's words so leave the line one line. The id stands as
//! it is in the lookup of the row, in the receipt's name and in the receipt. A write that
//! fails can leave its new file, `.<fence-id>.json.new`, in the receipts' directory; where
//! it fails behind the rename, at the directory's sync, the receipt stands whole behind
//! exit 2. An ending whose own line fails to be written exits 120, behind a receipt where the
//! tool wrote one; the run on another system than Linux exits 2 whatever becomes of its line.

pub const NAME: &str = "probe-fence";

#[cfg(target_os = "linux")]
pub use recorder::run;

#[cfg(target_os = "linux")]
mod recorder {
    use std::ffi::{OsStr, OsString};
    use std::fs;
    use std::io::{self, ErrorKind};
    use std::os::fd::{AsFd, BorrowedFd};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    use std::os::unix::process::ExitStatusExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Output, Stdio};
    use std::time::{Duration, Instant};

    use super::NAME;
    use crate::chaos_contract::ledger::ID;
    use crate::chaos_contract::{as_dict, as_list, get, row_id, text};
    use crate::chaos_harness::reach::DEADLINE;
    use crate::chaos_harness::{read_json, replace_file};
    use crate::chaos_judges::core::receipt::stamp_now;
    use crate::chaos_judges::core::{LEDGER_BYTES, receipt_directory};
    use crate::json::{self, Integer, Object, Text, Value};
    use crate::process::{
        Environment, INTERRUPT, Interrupted, exec_last, install_handlers, kept_within,
        refuse_ignored_sigchld,
    };
    use crate::shell;
    use crate::stream::{SLICE, catch_file_size_signal, emit, writable};
    use crate::text::escaped;
    use crate::tla_check::command::open_pipe;
    use crate::tools::json_field::document::Stop;

    const USAGE: &str = "usage: probe-fence LEDGER FENCE";
    /// The code points a receipt keeps of one command's output.
    const KEPT: usize = 4000;
    /// The bytes the tool keeps of each stream of a command: four, the longest encoding of a code
    /// point, for each code point a receipt keeps. The first [`KEPT`] code points of an output
    /// end within its first `BOUND` bytes, so they read from the kept bytes as from the whole.
    const BOUND: usize = 4 * KEPT;
    /// The longest run of one command. The reach probe ends its own commands at its
    /// [`DEADLINE`] and states the cause, so this bound stands above that one.
    const LIMIT: Duration = Duration::from_secs(120);
    const _: () = assert!(LIMIT.as_secs() > DEADLINE.as_secs());

    /// An ending for a cause other than the probe's own answer: exit 2 with `reason` behind the
    /// tool's name. Ahead of the removal it leaves an earlier receipt as it stands, and behind
    /// it the fence has no receipt, but where a write failed behind its rename, which leaves
    /// the new receipt. A removal that cannot be synced is such an ending behind the removal
    /// that starts no command.
    fn unrecorded(reason: impl Into<String>) -> Stop {
        Stop {
            code: 2,
            ..Stop::refused(reason)
        }
    }

    /// An ending at a recorded SIGINT, SIGTERM or SIGHUP: 128 plus the signal's number, the exit
    /// the crate's tools give a recorded signal, with `place` behind the signal in its line.
    fn signalled(stop: Interrupted, place: &str) -> Stop {
        Stop {
            code: u8::try_from(128 + stop.0).expect("each recorded signal is below 128"),
            ..Stop::refused(format!("signal {} ended the tool {place}", stop.0))
        }
    }

    /// An ending for a string of the row that the tool cannot start or cannot see end: exit 2
    /// with `why` behind the string.
    fn unrun(line: &Text, why: &str) -> Stop {
        unrecorded(format!("cannot run {}: {why}", line.repr()))
    }

    /// `prepared` is the command that starts `line`, a string of the row, in `top`. It splits
    /// the string by `split` of the module `shell`, encodes each word as a start takes it, the
    /// program first, and prepares the start's own search for that program. Of what can never
    /// start it refuses: a string that ends inside a quotation or behind a backslash that
    /// escapes nothing, a word that holds a surrogate no byte encodes or a NUL, a string of no
    /// word, a first word that is empty, and what the search refuses ahead of a start, a bare
    /// first word of more bytes than the system's limit of a name among it. `exec_last` asks its
    /// callers for a call directly ahead of the start, and this call stands ahead of the
    /// removal: the image it builds is the one a call at the start would build, since the tool
    /// changes neither the command nor its own environment between the two.
    fn prepared(line: &Text, top: &Path) -> Result<Command, Stop> {
        let cannot = |why: String| unrun(line, &why);
        let split = shell::split(line)
            .map_err(|_| cannot("it ends inside a quotation or behind a backslash".to_owned()))?;
        let encoded = |word: &Text| match word.to_os() {
            Some(bytes) if !bytes.as_bytes().contains(&0) => Ok(bytes),
            Some(_) => Err(cannot(format!("its word {} holds a NUL", word.repr()))),
            None => Err(cannot(format!(
                "its word {} cannot be encoded",
                word.repr()
            ))),
        };
        let words: Result<Vec<OsString>, Stop> = split.iter().map(encoded).collect();
        let mut words = words?.into_iter();
        let program = words
            .next()
            .ok_or_else(|| cannot("its words name no program".to_owned()))?;
        if program.is_empty() {
            return Err(cannot("its first word is empty".to_owned()));
        }
        let mut command = Command::new(program);
        command
            .args(words)
            .current_dir(top)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // The hook starts the program by `execve` alone, so a file the kernel refuses as no
        // executable is an error of the start under every C library, and no shell runs it.
        exec_last(&mut command, Environment::Inherited)
            .map_err(|error| cannot(error.to_string()))?;
        Ok(command)
    }

    /// `ran` starts `command`, which [`prepared`] made of `line`, and returns the command's
    /// exit status and its output as a receipt keeps it, read from the first [`BOUND`] bytes of
    /// each stream, which are all the capture keeps. A recorded signal ends the tool ahead
    /// of the start and while the command runs, and [`judged`] ends it behind the run.
    fn ran(line: &Text, command: &mut Command) -> Result<(i32, Text), Stop> {
        let cannot = |why: String| unrun(line, &why);
        INTERRUPT
            .check()
            .map_err(|stop| signalled(stop, &format!("ahead of its start of {}", line.repr())))?;
        let begun = Instant::now();
        let child = command.spawn().map_err(|error| cannot(error.to_string()))?;
        let (output, ended) = kept_within(child, LIMIT, BOUND, &INTERRUPT)
            .map_err(|stop| signalled(stop, &format!("while {} ran", line.repr())))?
            .map_err(|error| cannot(error.to_string()))?
            .ok_or_else(|| cannot(format!("it ran past {} seconds", LIMIT.as_secs())))?;
        judged(line, begun, output, ended)
    }

    /// `judged` is what the tool takes of `line`'s command, which it started behind the reading
    /// `begun` and whose end the capture saw at `ended`: the command's exit status and its
    /// `output` as a receipt keeps it. It reads no clock, so the time between the end the
    /// capture saw and this judgment refuses no command. A command whose end the capture saw
    /// more than [`LIMIT`] behind `begun`, and one whose end gives no exit status, ends the tool.
    fn judged(
        line: &Text,
        begun: Instant,
        output: Output,
        ended: Instant,
    ) -> Result<(i32, Text), Stop> {
        let cannot = |why: String| unrun(line, &why);
        // The capture's deadline stands `LIMIT` behind its own start, which follows `begun`,
        // and holds the ends of the two streams alone: the capture also gives the output of a
        // command whose exit it saw behind that deadline. The tool takes no end the capture
        // saw more than `LIMIT` behind `begun`.
        if ended.duration_since(begun) > LIMIT {
            let seconds = LIMIT.as_secs();
            return Err(cannot(format!(
                "it was not seen to end within {seconds} seconds"
            )));
        }
        // A refusal and an identity are read from an exit status. The end of a command that a
        // signal ended, or that stopped with the tool as its tracer, gives none.
        let Some(status) = output.status.code() else {
            let ended = output.status.signal().map(|signal| (signal, "ended"));
            let stopped = output
                .status
                .stopped_signal()
                .map(|signal| (signal, "stopped"));
            return Err(cannot(match ended.or(stopped) {
                Some((signal, how)) => {
                    format!("signal {signal} {how} it, so it has no exit status")
                }
                None => "its end gave no exit status".to_owned(),
            }));
        };
        let mut bytes = output.stdout;
        bytes.extend(output.stderr);
        let kept: String = String::from_utf8_lossy(&bytes).chars().take(KEPT).collect();
        Ok((status, Text::from(kept)))
    }

    /// `own` is the path of the ledger of the checkout at `top`, `chaos/ledger.json` under the
    /// top's resolved form, where `asked` names that file: its last name is `ledger.json` and
    /// its directory resolves to that checkout's `chaos` directory. The tool reads the returned
    /// path, so the ledger of another checkout gives it no row.
    fn own(top: &Path, asked: &Path) -> Result<PathBuf, Stop> {
        let other = |why: String| {
            let (asked, top) = (asked.display(), top.display());
            unrecorded(format!(
                "{asked} is not the ledger of the checkout at {top}: {why}"
            ))
        };
        if asked.file_name() != Some(OsStr::new("ledger.json")) {
            return Err(other("its last name is not ledger.json".to_owned()));
        }
        let resolved = |path: &Path| {
            fs::canonicalize(path)
                .map_err(|error| other(format!("{} cannot be resolved: {error}", path.display())))
        };
        let folder = asked.parent().filter(|folder| *folder != Path::new(""));
        let chaos = resolved(top)?.join("chaos");
        if resolved(folder.unwrap_or(Path::new(".")))? != chaos {
            return Err(other(
                "its directory is not that checkout's chaos directory".to_owned(),
            ));
        }
        Ok(chaos.join("ledger.json"))
    }

    /// `record` is one run of the tool: behind a written receipt its line for standard output,
    /// with no line feed at its end, and else its ending.
    fn record(top: &Path, args: &[OsString]) -> Result<String, Stop> {
        let [ledger, fence] = args else {
            return Err(Stop::exit(2, USAGE));
        };
        // The handlers stand ahead of the tool's first thread, which the capture of its first
        // command starts, so the calling thread is the one that takes a signal while they
        // register.
        install_handlers()
            .map_err(|error| unrecorded(format!("cannot install the signal handlers: {error}")))?;
        let fence = Text::from_os(fence);
        if !fence.to_str().is_some_and(|id| ID.is_match(id)) {
            let form = "lowercase letters and digits joined by single hyphens";
            return Err(unrecorded(format!(
                "{} is no fence id: {form}",
                fence.repr()
            )));
        }
        let ledger = read_json(&own(top, Path::new(ledger))?, LEDGER_BYTES)
            .map_err(|fault| unrecorded(fault.words().to_string()))?;
        // The fence's row is the one row of the ledger's list that holds its id: a list that
        // holds the id twice names no row for the tool to start.
        let mut rows = as_list(get(as_dict(&ledger), "fences"))
            .iter()
            .filter(|row| row_id(row) == Some(&fence));
        let Some(row) = rows.next() else {
            return Err(unrecorded(format!("the ledger holds no fence {fence}")));
        };
        if rows.next().is_some() {
            return Err(unrecorded(format!(
                "the ledger holds the fence {fence} more than once"
            )));
        }
        let probe = as_dict(get(as_dict(row), "probe"));
        let stated = |key: &str| match get(probe, key) {
            Value::String(line) if text(get(probe, key)) => Ok(line),
            _ => Err(unrecorded(format!(
                "the probe of fence {fence} states no {key}"
            ))),
        };
        let (identity, command, expect) =
            (stated("identity")?, stated("command")?, stated("expect")?);
        // Both strings are split and encoded, and the search of each start prepared, ahead of
        // the removal, so a string that one of them refuses leaves an earlier receipt as it stands.
        let (mut asks, mut probes) = (prepared(identity, top)?, prepared(command, top)?);
        let receipt = top
            .join("chaos/receipts/fences")
            .join(format!("{fence}.json"));
        // The capture's stop of a command past its limit needs this process as the command's
        // one waiter, which an ignored SIGCHLD takes from it.
        refuse_ignored_sigchld().map_err(unrecorded)?;
        let shown = receipt.display();
        // The removal and the write take the receipt by its name, so each stands behind this
        // judgment of the way to it: the receipt's directory lies under `chaos/receipts/` of the
        // top, and no name from there down to it is a link.
        let placed = || {
            receipt_directory(top, &Text::from_os(receipt.as_os_str()))
                .map(|(folder, _)| folder)
                .map_err(|refused| unrecorded(format!("cannot place {shown}: {}", refused.words)))
        };
        let folder = placed()?;
        INTERRUPT
            .check()
            .map_err(|stop| signalled(stop, &format!("ahead of its removal of {shown}")))?;
        match fs::remove_file(&receipt) {
            Err(error) if error.kind() != ErrorKind::NotFound => {
                return Err(unrecorded(format!("cannot remove {shown}: {error}")));
            }
            _ => {}
        }
        // A crash of the host can undo a removal that no sync of its directory followed, and
        // so bring the earlier receipt back behind an ending that wrote none.
        folder
            .sync_all()
            .map_err(|error| unrecorded(format!("cannot sync the removal of {shown}: {error}")))?;
        let (known, printed) = ran(identity, &mut asks)?;
        let who = printed.strip();
        if known != 0 || who.is_empty() {
            return Err(unrecorded(format!(
                "the identity command {} exited {known} and printed {}, where an identity exits 0 \
                 and prints a text, so the probe did not run",
                identity.repr(),
                printed.repr()
            )));
        }
        let (status, output) = ran(command, &mut probes)?;
        if status == 0 || !output.contains(expect) {
            return Err(Stop::refused(format!(
                "the probe of {fence} was not refused: it exited {status} and printed {}, where a \
                 refusal exits with another status than 0 and prints {}",
                output.repr(),
                expect.repr()
            )));
        }
        // A status that `ran` returns is an exit code, which Linux gives from 0 to 255.
        let exit_status =
            Integer::from(u64::try_from(status).expect("an exit code is no negative number"));
        let mut caller = Object::new();
        caller.insert("command", Value::String(identity.clone()));
        caller.insert("output", Value::String(who.clone()));
        let mut members = Object::new();
        members.insert("command", Value::String(command.clone()));
        members.insert("exit_status", Value::Integer(exit_status));
        members.insert("fence", Value::String(fence.clone()));
        members.insert("identity", Value::Object(caller));
        members.insert("output", Value::String(output));
        members.insert("ran", Value::String(Text::from(stamp_now())));
        members.insert("refused", Value::Bool(true));
        let written = json::indented_by_nonfinite(&Value::Object(members), 2) + "\n";
        // The write takes the receipt by its name, so the directory at that name is held to the
        // one the removal was synced through: a command can move that one aside and leave
        // another at its name.
        let entry = |folder: &fs::File| {
            let read = folder.metadata().map(|found| (found.dev(), found.ino()));
            read.map_err(|error| unrecorded(format!("cannot place {shown}: {error}")))
        };
        if entry(&folder)? != entry(&placed()?)? {
            return Err(unrecorded(format!(
                "cannot place {shown}: another directory stands at its place than at the removal"
            )));
        }
        INTERRUPT
            .check()
            .map_err(|stop| signalled(stop, &format!("ahead of its write of {shown}")))?;
        replace_file(&receipt, &written)
            .map_err(|fault| unrecorded(format!("cannot write {shown}: {}", fault.words())))?;
        Ok(format!(
            "{fence}: refused as {} (exit {status})",
            who.repr()
        ))
    }

    /// `said` writes `line` to `stream` in slices of at most [`SLICE`] bytes, each behind a wait
    /// until the stream can take a write. A signal the tool has recorded ends that wait, and
    /// `said` then drops what is left of the line: the handlers only record a signal, and a
    /// plain write retries an interrupted call, so a stream that takes nothing, such as a pipe
    /// another writer filled and nobody reads, would hold the tool behind its last command for
    /// good. A pipe is written through a second open of it that does not block, and `stream` keeps its
    /// mode: a pipe that another writer fills between the wait and the write refuses the slice, which
    /// then waits again. Where no second open is made, as for a stream that is no pipe, such a writer
    /// can hold the slice's write until the stream's reader drains it.
    ///
    /// # Errors
    ///
    /// The write of a slice fails.
    fn said(stream: BorrowedFd<'_>, line: &str) -> io::Result<()> {
        let pipe = open_pipe(stream).ok().flatten();
        let sink = pipe.as_ref().map_or(stream, AsFd::as_fd);
        let mut rest = line;
        while !rest.is_empty() && writable(sink, || INTERRUPT.check()).is_ok() {
            let (slice, after) = rest.split_at(rest.floor_char_boundary(SLICE));
            match emit(sink, slice) {
                // The pipe took none of the slice, which is no longer than `PIPE_BUF`.
                Err(error) if pipe.is_some() && error.kind() == ErrorKind::WouldBlock => {}
                wrote => {
                    wrote?;
                    rest = after;
                }
            }
        }
        Ok(())
    }

    /// `run` ends as the record of `args` under `top` ends: with 0 behind the record's line on
    /// standard output, and else with the ending's code behind its line on standard error. Each
    /// line the record builds stands in its escaped form ahead of its line feed: an id that ends
    /// in a line feed, a path or an error's words that hold one leave the line one line. The
    /// line goes through [`said`], so a recorded signal drops the line, or what is left of it,
    /// where its stream has no room, and changes no exit; a write that fails turns the exit into
    /// 120. `run` catches SIGXFSZ ahead of the record, so a write past the soft file size limit
    /// fails as a write, and returns 2 behind one line where the signal cannot be caught.
    pub fn run(top: &Path, args: &[OsString]) -> u8 {
        let stderr = io::stderr();
        if let Err(error) = catch_file_size_signal() {
            let line = format!("{NAME}: SIGXFSZ cannot be caught: {error}\n");
            return emit(stderr.as_fd(), &line).map_or(120, |()| 2);
        }
        let (code, written) = match record(top, args) {
            Ok(line) => (0, said(io::stdout().as_fd(), &(escaped(&line) + "\n"))),
            Err(stop) if stop.named => {
                let line = format!("{NAME}: {}\n", escaped(&stop.stderr));
                (stop.code, said(stderr.as_fd(), &line))
            }
            Err(stop) => (stop.code, said(stderr.as_fd(), &stop.stderr)),
        };
        written.map_or(120, |()| code)
    }

    #[cfg(test)]
    mod tests {
        use std::os::unix::process::ExitStatusExt;
        use std::process::{ExitStatus, Output};
        use std::time::{Duration, Instant};

        use super::{LIMIT, Stop, Text, judged};

        /// The command began 121 seconds ahead of the clock's reading at this case's start, so a
        /// judgment that reads the clock finds it a second past the limit of 120 seconds, and the
        /// capture saw its end, an exit with status 3 behind a line on each stream, 120 seconds
        /// behind its start: the tool takes the status and both lines. An end the capture saw a
        /// nanosecond later is one the tool does not take. A tool that judges by the clock it
        /// reads behind the capture's return refuses both ends.
        #[test]
        fn a_command_is_judged_by_the_time_its_end_was_seen_whatever_the_clock_reads_behind_it() {
            let line = Text::from("stand-in");
            let output = || Output {
                status: ExitStatus::from_raw(3 << 8),
                stdout: b"probed\n".to_vec(),
                stderr: b"denied\n".to_vec(),
            };
            let begun = Instant::now()
                .checked_sub(LIMIT + Duration::from_secs(1))
                .expect("the clock holds an instant 121 seconds ahead of its reading");
            assert_eq!(
                judged(&line, begun, output(), begun + LIMIT),
                Ok((3, Text::from("probed\ndenied\n")))
            );
            let late = begun + LIMIT + Duration::from_nanos(1);
            assert_eq!(
                judged(&line, begun, output(), late),
                Err(Stop {
                    code: 2,
                    stdout: String::new(),
                    stderr: "cannot run 'stand-in': it was not seen to end within 120 seconds"
                        .to_owned(),
                    named: true,
                })
            );
        }
    }
}

#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"probe-fence: the recorder runs on Linux alone\n");
    2
}
