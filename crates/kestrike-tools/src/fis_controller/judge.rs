//! [`judge`] starts one `python3` child that asks `scripts/hardware-lane.py` whether a receipt
//! credits a launch.

use std::fmt;
use std::io::{self, Write};
use std::path::Path;
use std::process::Command;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use crate::environ::{self, Environ};
use crate::host_stop::{self, Ended, Interrupted, Record};
use crate::json::{self, Value};
use crate::text::{Text, text};

const PYTHON: &str = "python3";

const LANE: &str = "scripts/hardware-lane.py";

pub const LINES: &str = r#"import importlib.util, json, sys
spec = importlib.util.spec_from_file_location("hardware_lane", sys.argv[1])
lane = importlib.util.module_from_spec(spec)
spec.loader.exec_module(lane)
receipt, expected = json.loads(sys.stdin.buffer.read()), json.loads(sys.argv[3])
try:
    answer = lane.judge_launch(sys.argv[2], receipt, expected)
except (*lane.FAULTS, RecursionError, lane.Stop) as error:
    answer = {"raised": str(error)}
json.dump(answer, sys.stdout)
"#;

const NAMED: [&str; 1] = ["the hardware judge"];

/// `WRITER_GRACE` bounds the wait for the writer thread's result after `host_stop::output` returns.
const WRITER_GRACE: Duration = Duration::from_secs(2);

const QUOTED: usize = 200;

#[derive(Clone, Copy, Debug)]
pub struct Judgment<'a> {
    pub top: &'a Path,
    pub hardware_manifest: &'a Path,
    pub identity: &'a Value,
    pub receipt: &'a [u8],
    pub limit: Duration,
    pub environ: &'a Environ,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Judged {
    /// An empty list credits the receipt.
    Reasons(Vec<Text>),
    /// The text describes the failure that prevented [`judge`] from accepting a result.
    Unjudged(Text),
}

/// # Errors
///
/// [`judge`] propagates interruptions as `Err(Interrupted)`.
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
    // `output` takes `command`, which owns this process's copy of `reader`. Once `output` drops it
    // and all other read handles close, a pending `write_all` in the writer thread fails with a
    // broken pipe.
    let answered = match host_stop::output(record, command, &NAMED, judgment.limit) {
        Err(Ended::Interrupted(signal)) => return Err(signal),
        Err(Ended::Failed(failed)) => Err(failed),
        Ok(answer) => Ok(answer),
    };
    let wrote = written.recv_timeout(WRITER_GRACE);
    let unwritten = match wrote {
        Ok(Ok(())) => None,
        Ok(Err(error)) => Some(format!("ended with: {error}")),
        Err(_) => Some("did not end".to_owned()),
    };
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

fn read(answer: &str) -> Judged {
    let reasons = |items: &[Value]| {
        items
            .iter()
            .map(|item| match item {
                Value::String(reason) => Some(reason.clone()),
                _ => None,
            })
            .collect::<Option<Vec<Text>>>()
    };
    match json::parse(answer) {
        Ok(Value::Array(items)) => {
            reasons(&items).map_or_else(|| shapeless(answer), Judged::Reasons)
        }
        Ok(Value::Object(fields)) if fields.len() == 1 => match fields.get("raised") {
            Some(Value::String(raised)) => Judged::Unjudged(raised.clone()),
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
