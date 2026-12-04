//! [`judge`] starts one `python3` child that asks `scripts/hardware-lane.py` whether a receipt
//! credits a launch.
//!
//! Each receive of the receipt writer's result waits at most one [`SLICE`] and at most the time
//! left of `WRITER_GRACE` when the receive starts. A timeout of a receive that started with at
//! most one `SLICE` left ends the wait. A receive that starts after the grace's end still takes a
//! result the writer has already queued, so scheduling delay can extend the grace.

use std::fmt;
use std::io::{self, Write};
use std::path::Path;
use std::process::Command;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use crate::environ::{self, Environ};
use crate::host_stop::{self, Ended, Interrupted, Record, SLICE};
use crate::json::{self, Value};
use crate::text::{Text, text};

const PYTHON: &str = "python3";

const LANE: &str = "scripts/hardware-lane.py";

/// The child runs `python3 -I -c LINES <lane file> <hardware manifest> <identity>`
/// with the receipt on standard input. Ahead of the lane file's load it duplicates descriptor 1
/// for its answer and points descriptor 1 at descriptor 2, so what `scripts/hardware-lane.py`
/// prints at its load or inside `judge_launch` reaches the child's standard error and the answer
/// stands alone on its standard output. A process forked through `os.fork` closes its copy of the
/// duplicate. Where the duplicate's number names another file at the answer's write, the program
/// raises `OSError` and exits nonzero.
pub const LINES: &str = r#"import importlib.util, io, json, os, sys
kept = [os.dup(1)]
held = os.fstat(kept[0])
def released():
    while kept:
        os.close(kept.pop())
os.register_at_fork(after_in_child=released)
os.dup2(2, 1)
sys.stdout = sys.__stdout__ = io.TextIOWrapper(
    io.FileIO(1, "w", closefd=False), sys.stdout.encoding, sys.stdout.errors, write_through=True)
spec = importlib.util.spec_from_file_location("hardware_lane", sys.argv[1])
lane = importlib.util.module_from_spec(spec)
spec.loader.exec_module(lane)
receipt, expected = json.loads(sys.stdin.buffer.read()), json.loads(sys.argv[3])
try:
    answer = lane.judge_launch(sys.argv[2], receipt, expected)
except (*lane.FAULTS, RecursionError, lane.Stop) as error:
    answer = {"raised": str(error)}
out = kept.pop()
if not os.path.samestat(os.fstat(out), held):
    raise OSError("the answer's descriptor names another file than the child's standard output")
with os.fdopen(out, "w") as stream:
    json.dump(answer, stream)
"#;

const NAMED: [&str; 1] = ["the hardware judge"];

/// `WRITER_GRACE` bounds the wait for the writer thread's result after `host_stop::output` returns.
const WRITER_GRACE: Duration = Duration::from_secs(2);

const QUOTED: usize = 200;

#[derive(Clone, Copy)]
pub struct Judgment<'a> {
    pub top: &'a Path,
    pub hardware_manifest: &'a Path,
    pub identity: &'a Value,
    pub receipt: &'a [u8],
    pub limit: Duration,
    pub environ: &'a Environ,
}

impl fmt::Debug for Judgment<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Judgment")
            .field("top", &self.top)
            .field("hardware_manifest", &self.hardware_manifest)
            .field("identity", &self.identity)
            .field("receipt_bytes", &self.receipt.len())
            .field("limit", &self.limit)
            .field("environ_variables", &self.environ.len())
            .finish()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Judged {
    /// An empty list credits the receipt.
    Reasons(Vec<Text>),
    /// The text describes the failure that prevented [`judge`] from accepting a result.
    Unjudged(Text),
}

/// If the calling process ignores `SIGPIPE` or its handler returns, a `write_all` to a pipe whose last
/// reader has closed returns `EPIPE` to the writing thread; under the default action of `SIGPIPE` that
/// write ends the process.
///
/// `judge` returns [`Judged::Unjudged`] without a further read of `record` when the `PATH` search,
/// the pipe or the writer thread's start fails. A signal stored after the entry read then stays in
/// the record, and [`Episode::finish`](super::Episode::finish) reads `record` after the judge.
///
/// # Errors
///
/// [`Interrupted`] carries the signal that a read of `record` raised.
pub fn judge(record: &mut Record<'_>, judgment: &Judgment<'_>) -> Result<Judged, Interrupted> {
    record.read()?;
    let Some(program) = host_stop::find(judgment.environ, PYTHON) else {
        return Ok(unjudged("no directory of PATH holds an executable python3"));
    };
    let (reader, writer) = match io::pipe() {
        Ok(ends) => ends,
        Err(error) => return Ok(unjudged(format_args!("the receipt's pipe failed: {error}"))),
    };
    let mut command = Command::new(program);
    command
        .args(["-I", "-c", LINES])
        .arg(judgment.top.join(LANE))
        .arg(judgment.hardware_manifest)
        .arg(json::text(judgment.identity))
        .env_clear()
        .stdin(reader);
    environ::give(&mut command, judgment.environ);
    let bytes = judgment.receipt.to_vec();
    let (done, written) = mpsc::channel();
    let spawned = thread::Builder::new().spawn(move || {
        let mut writer = writer;
        // `writer` closes when this closure returns, after the send of the `write_all` result.
        let _ = done.send(writer.write_all(&bytes));
    });
    if let Err(error) = spawned {
        return Ok(unjudged(format_args!(
            "the receipt's writer did not start: {error}"
        )));
    }
    record.read()?;
    // `output` takes `command`, which owns this process's copy of `reader`. Once `output` drops it
    // and all other read handles close, a pending `write_all` in the writer thread fails with a
    // broken pipe.
    let answered = match host_stop::output(record, command, &NAMED, judgment.limit) {
        Err(Ended::Interrupted(signal)) => return Err(signal),
        Err(Ended::Failed(failed)) => Err(failed),
        Ok(answer) => Ok(answer),
    };
    let unwritten = match wait_written(record, &written)? {
        Some(Ok(())) => None,
        Some(Err(error)) => Some(format!("ended with: {error}")),
        None => Some("did not end".to_owned()),
    };
    record.read()?;
    match (answered, unwritten) {
        (Err(failed), None) => Ok(unjudged(failed)),
        (Err(failed), Some(write)) => Ok(unjudged(format_args!(
            "{failed}; the receipt's write {write}"
        ))),
        (Ok(_), Some(write)) => Ok(unjudged(format_args!(
            "the receipt's bytes did not reach the judge whole: the write {write}"
        ))),
        (Ok(answer), None) => Ok(read(&answer)),
    }
}

/// `wait_written` returns `None` if `WRITER_GRACE` elapses from the call before the writer sends a
/// result, and reads `record` before each slice of at most [`SLICE`].
fn wait_written(
    record: &mut Record<'_>,
    written: &mpsc::Receiver<io::Result<()>>,
) -> Result<Option<io::Result<()>>, Interrupted> {
    let end = Instant::now() + WRITER_GRACE;
    loop {
        record.read()?;
        let left = end.saturating_duration_since(Instant::now());
        match written.recv_timeout(left.min(SLICE)) {
            Ok(result) => return Ok(Some(result)),
            Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(None),
            Err(mpsc::RecvTimeoutError::Timeout) if left <= SLICE => return Ok(None),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
}

fn read(answer: &str) -> Judged {
    match json::parse(answer) {
        Ok(Value::Array(items)) => items
            .into_iter()
            .map(|item| match item {
                Value::String(reason) => Some(reason),
                _ => None,
            })
            .collect::<Option<Vec<Text>>>()
            .map_or_else(|| shapeless(answer), Judged::Reasons),
        Ok(Value::Object(mut fields)) if fields.len() == 1 => match fields.remove("raised") {
            Some(Value::String(raised)) => Judged::Unjudged(raised),
            _ => shapeless(answer),
        },
        _ => shapeless(answer),
    }
}

fn shapeless(answer: &str) -> Judged {
    let shown: String = answer.chars().take(QUOTED).collect();
    Judged::Unjudged(text!(
        "the hardware judge answered neither its reasons nor its refusal: ",
        Text::from(shown).repr()
    ))
}

fn unjudged(words: impl fmt::Display) -> Judged {
    Judged::Unjudged(Text::from(words.to_string()))
}
