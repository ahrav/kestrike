//! The tool `probe-fence` records the probe of one fence of the chaos contract.
//!
//! ```sh
//! bash scripts/tool.sh probe-fence chaos/ledger.json <fence-id>
//! ```
//!
//! The tool reads the fence's row from the ledger and removes the fence's receipt,
//! `chaos/receipts/fences/<fence-id>.json` under the checkout's top. Ahead of the removal, and
//! again ahead of the write, it holds the receipt's directory to its place: under
//! `chaos/receipts/` of the top, with no link on the way down to it. The removal and the write
//! take the receipt by its name, and the removal is synced through the directory that judgment
//! opened, so that a crash of the host does not bring the earlier receipt back.
//!
//! Behind the removal the tool starts the row's `probe.identity` and its `probe.command`, in
//! that order. Each string is split into words by `split` of the crate's module `shell`, whose
//! text states its rules for blanks, quotations and backslashes, with nothing in a word
//! expanded. Its words are started by `execve` alone, with no shell, in the checkout's top, with
//! the tool's own environment and standard input. A command's output is its standard output with
//! its standard error behind it, read as UTF-8 with U+FFFD in the place of each malformed
//! sequence and cut to its first 4,000 code points. A command that the tool does not see end
//! within 120 seconds of its start ends the tool, which stops the command it started and no
//! process below it. A command that ends in time and leaves a process that holds its output open
//! ends the tool so as well, at 120 seconds, with the line `it ran past 120 seconds`, exit 2 and
//! no receipt.
//!
//! The tool writes a receipt only for a refused probe, one that exited with another status than 0
//! and whose output, cut as above, holds the row's `probe.expect`: the receipt's own text is what
//! the contract's validator reads a refusal from. Every other ending behind the removal leaves
//! the fence with no receipt, a failed write apart, so a receipt the tool wrote records its row's
//! two strings as the tool started them and a refusal. An ending ahead of the removal starts no
//! command and leaves an earlier receipt as it stands: words, an id, a ledger or a row the tool
//! cannot read, a fence the ledger does not hold, a start with SIGCHLD ignored, a receipts'
//! directory that is absent or that stands outside its place or behind a link, and a receipt the
//! tool cannot remove. The judgment of the receipts' directory comes a second time, ahead of the
//! write: where the directory was moved or put behind a link while the commands ran, the tool
//! ends there with exit 2, behind both commands, with the earlier receipt gone and none written.
//! The tool compares no receipt with a row: whether a stored receipt is stale is the validator's
//! judgment.
//!
//! A receipt holds the fence's id, the two strings, the identity's output with the white space at
//! its ends stripped, the probe's output and exit status, the time of the write and `refused`,
//! with sorted keys, two spaces a level and one line feed at its end. The text goes whole into a
//! new file beside the receipt's path, which takes that path once the file is synced.
//!
//! The tool runs the strings of the ledger it is given and writes under the checkout it is
//! started from; the chaos guide's step names that checkout's own ledger. One run of the tool at
//! a time records a fence: `replace_file`, which puts the receipt in place, takes one caller at a
//! time for a path.
//!
//! The tool exits 0 behind a written receipt, with one line on standard output. It exits 1 for a
//! probe that was not refused, and 2 for words it cannot read, an id of another form than the
//! ledger's ids, a ledger or a row it cannot read, a receipts' directory out of its place, a
//! receipt it cannot remove or write, a removal it cannot sync, a command that does not start or
//! that it does not see end within 120 seconds, and an identity command that fails or prints
//! nothing, which ends the tool ahead of the probe. Each of those exits writes one line on
//! standard error. A write that fails can leave its new file, `.<fence-id>.json.new`, in the
//! receipts' directory; where it fails behind the rename, at the directory's sync, the receipt
//! stands whole behind exit 2. An ending whose own line cannot be written exits 120, behind a
//! receipt where the tool wrote one.

pub const NAME: &str = "probe-fence";

#[cfg(target_os = "linux")]
pub use recorder::run;

#[cfg(target_os = "linux")]
mod recorder {
    use std::ffi::OsString;
    use std::fs;
    use std::io::ErrorKind;
    use std::path::Path;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    use super::NAME;
    use crate::chaos_contract::ledger::ID;
    use crate::chaos_contract::{as_dict, get, rows_by_id, text};
    use crate::chaos_harness::reach::DEADLINE;
    use crate::chaos_harness::{read_json, replace_file};
    use crate::chaos_judges::core::receipt::stamp_now;
    use crate::chaos_judges::core::{LEDGER_BYTES, receipt_directory};
    use crate::json::{self, Integer, Object, Text, Value};
    use crate::process::{
        Environment, Interrupt, captured_within, exec_last, refuse_ignored_sigchld,
    };
    use crate::python::returncode;
    use crate::shell;
    use crate::tools::json_field::document::{Stop, finish};

    const USAGE: &str = "usage: probe-fence LEDGER FENCE";
    /// The code points a receipt keeps of one command's output.
    const KEPT: usize = 4000;
    /// The longest run of one command. The reach probe ends its own commands at its
    /// [`DEADLINE`] and states the cause, so this bound stands above that one.
    const LIMIT: Duration = Duration::from_secs(120);
    const _: () = assert!(LIMIT.as_secs() > DEADLINE.as_secs());

    /// An ending with no receipt for a cause other than the probe's own answer: exit 2 with
    /// `reason` behind the tool's name.
    fn unrecorded(reason: impl Into<String>) -> Stop {
        Stop {
            code: 2,
            ..Stop::refused(reason)
        }
    }

    /// `ran` starts `line` in `top` and returns its exit status, negative for the signal that
    /// ended it, and its output as a receipt keeps it.
    fn ran(line: &Text, top: &Path) -> Result<(i32, Text), Stop> {
        let cannot = |why: String| unrecorded(format!("cannot run {}: {why}", line.repr()));
        let words = shell::split(line)
            .map_err(|_| cannot("it ends inside a quotation or behind a backslash".to_owned()))?;
        let words: Option<Vec<OsString>> = words.iter().map(Text::to_os).collect();
        let Some([program, arguments @ ..]) = words.as_deref() else {
            return Err(cannot("its words name no program".to_owned()));
        };
        let mut command = Command::new(program);
        command
            .args(arguments)
            .current_dir(top)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // The hook starts the program by `execve` alone, so a file the kernel refuses as no
        // executable is an error of the start under every C library, and no shell runs it.
        exec_last(&mut command, Environment::Inherited)
            .map_err(|error| cannot(error.to_string()))?;
        let begun = Instant::now();
        let child = command.spawn().map_err(|error| cannot(error.to_string()))?;
        let output = captured_within(child, LIMIT, &Interrupt::new())
            .map_err(|stop| cannot(format!("signal {} ended its run", stop.0)))?
            .map_err(|error| cannot(error.to_string()))?
            .ok_or_else(|| cannot(format!("it ran past {} seconds", LIMIT.as_secs())))?;
        // The capture gives the output of a command that closed both streams within the limit
        // and whose end it first saw behind it. The tool takes no end it saw that late.
        if begun.elapsed() > LIMIT {
            let seconds = LIMIT.as_secs();
            return Err(cannot(format!(
                "it was not seen to end within {seconds} seconds"
            )));
        }
        let mut bytes = output.stdout;
        bytes.extend(output.stderr);
        let kept: String = String::from_utf8_lossy(&bytes).chars().take(KEPT).collect();
        Ok((returncode(output.status), Text::from(kept)))
    }

    fn record(top: &Path, args: &[OsString]) -> Result<String, Stop> {
        let [ledger, fence] = args else {
            return Err(Stop::exit(2, USAGE));
        };
        let fence = Text::from_os(fence);
        if !fence.to_str().is_some_and(|id| ID.is_match(id)) {
            let form = "lowercase letters and digits joined by single hyphens";
            return Err(unrecorded(format!(
                "{} is no fence id: {form}",
                fence.repr()
            )));
        }
        let ledger = read_json(Path::new(ledger), LEDGER_BYTES)
            .map_err(|fault| unrecorded(fault.words().to_string()))?;
        let rows = rows_by_id(get(as_dict(&ledger), "fences"));
        let Some(row) = rows.get(&fence) else {
            return Err(unrecorded(format!("the ledger holds no fence {fence}")));
        };
        let probe = as_dict(get(row, "probe"));
        let stated = |key: &str| match get(probe, key) {
            Value::String(line) if text(get(probe, key)) => Ok(line),
            _ => Err(unrecorded(format!(
                "the probe of fence {fence} states no {key}"
            ))),
        };
        let (identity, command, expect) =
            (stated("identity")?, stated("command")?, stated("expect")?);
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
        let (known, who) = ran(identity, top)?;
        let who = who.strip();
        if known != 0 || who.is_empty() {
            return Err(unrecorded(format!(
                "the identity command {} exited {known} or printed nothing, so the probe did not run",
                identity.repr()
            )));
        }
        let (status, output) = ran(command, top)?;
        if status == 0 || !output.contains(expect) {
            return Err(Stop::refused(format!(
                "the probe of {fence} was not refused: it exited {status}, where a refusal exits with \
                 another status than 0 and prints {}",
                expect.repr()
            )));
        }
        let exit_status = Integer::from_digits(status < 0, &status.unsigned_abs().to_string())
            .expect("the magnitude of a status is written in decimal digits");
        let mut shown = Object::new();
        shown.insert("command", Value::String(identity.clone()));
        shown.insert("output", Value::String(who.clone()));
        let mut members = Object::new();
        members.insert("command", Value::String(command.clone()));
        members.insert("exit_status", Value::Integer(exit_status));
        members.insert("fence", Value::String(fence.clone()));
        members.insert("identity", Value::Object(shown));
        members.insert("output", Value::String(output));
        members.insert("ran", Value::String(Text::from(stamp_now())));
        members.insert("refused", Value::Bool(true));
        let written = json::indented_by_nonfinite(&Value::Object(members), 2) + "\n";
        placed()?;
        replace_file(&receipt, &written).map_err(|fault| {
            let shown = receipt.display();
            unrecorded(format!("cannot write {shown}: {}", fault.words()))
        })?;
        Ok(format!(
            "{fence}: refused as {} (exit {status})\n",
            who.repr()
        ))
    }

    /// `run` ends as [`finish`] ends the record of `args` under `top`.
    pub fn run(top: &Path, args: &[OsString]) -> u8 {
        finish(NAME, || record(top, args))
    }
}

#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"probe-fence: the recorder runs on Linux alone\n");
    2
}
