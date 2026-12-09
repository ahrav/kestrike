//! [`Served`] answers questions about the Quint runner's cases from one child process that loads
//! `quint/check.py` at its first request and reads one JSON request per line from its standard
//! input. If loading raises an exception, the child loads again at the next request.
//!
//! The child ends when its standard input closes, so it ends with this process. Each answer is
//! subject to the configured timeout on the monotonic clock ([`ANSWER_LIMIT`] for
//! [`Served::start`]). On timeout or a failed write or read, [`Served`] kills and reaps the child
//! and every later request fails.

use std::ffi::OsStr;
use std::io::{self, BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::environ::Environ;
use crate::genmc::refusal::{Error, tool_failure};
use crate::json::{self, Integer, Object, Value};
use crate::process::{refuse_ignored_sigchld, spawned};
use crate::text::Text;

/// The script, as a path below the checkout's top.
const SCRIPT: &str = "quint/check.py";

/// The time one answer may take, the script's load included for the first.
pub const ANSWER_LIMIT: Duration = Duration::from_secs(60);

/// The program the child runs: it loads the script named by its first argument, answers each
/// request line with one JSON line containing either `returned` (the result) or `raised` (an
/// object with `kind` and `sentence` fields), and ends at the end of its input. `kind` holds the
/// name of the first matching class in `KINDS`, or `other` if none matches. An error the script's
/// load raises reaches the reply as `Unloaded`, whose sentence names the script and the error's
/// `repr`. A `properties` request reads the named model and each committed file it compares a
/// case's copy with through `bounded`, once a path: the path resolves under the models directory
/// and names a regular UTF-8 file of at most `SOURCE_BYTES` bytes on the descriptor it is read
/// from, and for any other path the answer is `unreadable` with the reader's sentence.
const PROGRAM: &str = r#"
import functools, hashlib, importlib.util, json, os, pathlib, re, stat, sys
spec = importlib.util.spec_from_file_location("quint_check", sys.argv[1])
runner = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = runner

class Unloaded(Exception):
    pass

class Unreadable(Exception):
    pass

KINDS = (Unloaded, OSError, KeyError, IndexError, ValueError, RuntimeError, TypeError, AttributeError)
loaded, cases = False, None

def table():
    global cases
    if cases is None:
        listed = {}
        for case in runner.cases():
            listed.setdefault(case.name, case)
        cases = listed
    return cases

def answer(request):
    global loaded
    if not loaded:
        try:
            spec.loader.exec_module(runner)
        except Exception as error:
            raise Unloaded(f"{sys.argv[1]} fails to load: {error!r}") from error
        loaded = True
    word = request["word"]
    if word == "properties":
        try:
            return properties(request["model"])
        except Unreadable as error:
            return {"unreadable": str(error)}
    if word == "constants":
        return {"CONSTANTS": runner.CONSTANTS, "REPLAY_TRACES": runner.REPLAY_TRACES,
                "REPLAY_ACTIONS": list(runner.REPLAY_ACTIONS), "SAMPLES": runner.SAMPLES,
                "WITNESSES": list(runner.WITNESSES)}
    case = table()[request["case"]]
    if word == "command":
        return runner.command(case, request["quint"], pathlib.Path(request["directory"]), request["port"])
    if word == "case":
        return {"constants": runner.constants(case), "replays": runner.replay_traces(case) is not None}
    if word == "inputs":
        return list(runner.inputs(case, pathlib.Path(sys.argv[1]).parent).items())
    if word == "judge":
        return runner.judge(case, request["log"], request["returncode"])
    raise LookupError(word)

NAME = re.compile(r"[A-Za-z_]\w*")
LEXEME = re.compile(r'"(?:\\.|[^"\\])*"|//[^\n]*|/\*.*?(?:\*/|\Z)', re.S)
DEFINITION = r"^ {2}(?:pure )?(?:val|temporal) (\w+)\b"
BODY = re.compile(r"^ {2}(?:pure )?(?:val|temporal) (\w+)(?:\s*:[^=\n]*)? = (.*?)(?=^(?:\}| ?[^\s}]| {2}[^\s}])|\Z)", re.M | re.S)
CONNECTIVE = re.compile(r"\b(?:or|implies|iff|xor|if|else|match|val|def|nondet|pure|all|any)\b")
OPEN, CLOSE = {"(": 1, "[": 1, "{": 1}, {")": 1, "]": 1, "}": 1}
SOURCE_BYTES = 8 << 20

def code(source):
    return LEXEME.sub(lambda token: token[0] if token[0][0] == '"' else re.sub(r"[^\n]", " ", token[0]), source)

def top_level(text, separator):
    pieces, depth, start, at = [], 0, 0, 0
    while at < len(text):
        depth += OPEN.get(text[at], 0) - CLOSE.get(text[at], 0)
        if depth == 0 and text.startswith(separator, at):
            pieces.append(text[start:at].strip())
            start = at = at + len(separator)
            continue
        at += 1
    return [*pieces, text[start:].strip()]

def outside(text):
    kept, depth = [], 0
    for char in text:
        depth += OPEN.get(char, 0)
        if depth == 0:
            kept.append(char)
        depth -= CLOSE.get(char, 0)
    return "".join(kept)

def conjuncts(body):
    block = re.fullmatch(r"and \{(.*)\}", body)
    if block:
        pieces = top_level(block[1], ",")
    else:
        pieces = top_level(body, " and ")
        if any(CONNECTIVE.search(outside(piece)) for piece in pieces):
            return []
    return [piece for piece in pieces if NAME.fullmatch(piece)]

def reached(scope, extra, name):
    bodies = {}
    for text in (scope, extra):
        bodies.update((match[1], " ".join(match[2].split())) for match in BODY.finditer(text))
    found, pending = set(), [name]
    while pending:
        name = pending.pop()
        if name not in found:
            found.add(name)
            pending += conjuncts(bodies.get(name, ""))
    return found

@functools.cache
def bounded(path, under):
    try:
        file = path.resolve(strict=True)
        if not file.is_relative_to(under.resolve(strict=True)):
            raise ValueError(f"it resolves outside {under}")
        with os.fdopen(os.open(file, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as handle:
            if not stat.S_ISREG(os.fstat(handle.fileno()).st_mode):
                raise ValueError("it is no regular file")
            data = handle.read(SOURCE_BYTES + 1)
        if len(data) > SOURCE_BYTES:
            raise ValueError(f"it holds more than {SOURCE_BYTES} bytes")
        return data, data.decode("utf-8"), file
    except (OSError, ValueError, RuntimeError) as error:
        raise Unreadable(f"{path} cannot be read: {error}") from error

def unmutated(case, source):
    if case.mutations:
        return False
    copies = runner.inputs(case, source)
    return all(text == bounded(source / name, source)[1] for name, text in copies.items() if (source / name).is_file())

def properties(model):
    source = pathlib.Path(sys.argv[1]).resolve().parent
    data, text, file = bounded(source / model, source)
    blanked, found = code(text), set()
    for case in runner.cases():
        if case.command not in ("tlc", "simulate") or case.expected != "ok" or not (
                case.family == file.stem or (case.family == "join" and file.name == "joins.qnt")):
            continue
        if not unmutated(case, source):
            continue
        scope = runner.join_checks.module_text(blanked, runner.join_checks.projection(case)[1]["module"]) \
            if case.family == "join" else blanked
        defined = set(re.findall(DEFINITION, scope, re.M))
        found |= reached(scope, code(case.extra), case.invariant or case.temporal) & defined
    return {"properties": sorted(found), "sha256": hashlib.sha256(data).hexdigest()}

for line in sys.stdin:
    try:
        reply = json.dumps({"returned": answer(json.loads(line))})
    except Exception as error:
        kind = next((kind.__name__ for kind in KINDS if isinstance(error, kind)), "other")
        reply = json.dumps({"raised": {"kind": kind, "sentence": str(error)}})
    sys.stdout.write(reply + "\n")
    sys.stdout.flush()
"#;

struct Serving {
    child: Child,
    requests: ChildStdin,
    answers: Receiver<io::Result<String>>,
    reader: JoinHandle<()>,
}

pub struct Served {
    serving: Option<Serving>,
    limit: Duration,
}

fn failed(words: String) -> Error {
    tool_failure(words)
}

impl Served {
    /// `start` starts `python3 -I -B -c <program> <top>/quint/check.py` with `environ`, its
    /// standard input and output as pipes and its standard error as the null device.
    ///
    /// # Errors
    ///
    /// `start` returns [`Error::Os`] for a start that fails.
    pub fn start(top: &Path, environ: &Environ) -> Result<Self, Error> {
        Self::start_within(top, environ, ANSWER_LIMIT)
    }

    pub(crate) fn start_within(
        top: &Path,
        environ: &Environ,
        limit: Duration,
    ) -> Result<Self, Error> {
        refuse_ignored_sigchld().map_err(failed)?;
        let script = top.join(SCRIPT);
        let mut child = spawned(OsStr::new("python3"), environ, &mut |command| {
            command
                .args(["-I", "-B", "-c", PROGRAM])
                .arg(&script)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            Ok(())
        })
        .map_err(Error::Os)?;
        let (Some(requests), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(failed("the runner's child has no pipes".to_owned()));
        };
        let (sender, answers) = mpsc::channel();
        let started = std::thread::Builder::new().spawn(move || {
            for line in BufReader::new(output).lines() {
                let ended = line.is_err();
                if sender.send(line).is_err() || ended {
                    break;
                }
            }
        });
        let reader = match started {
            Ok(reader) => reader,
            Err(error) => {
                drop(requests);
                let _ = child.kill();
                let _ = child.wait();
                return Err(failed(format!("the runner's child has no reader: {error}")));
            }
        };
        Ok(Self {
            serving: Some(Serving {
                child,
                requests,
                answers,
                reader,
            }),
            limit,
        })
    }

    /// `stop` closes the child's input, kills the child and reaps it. It joins the reader thread
    /// only where `reader.is_finished()`; a reader still blocked on the output pipe is detached and
    /// its next `send` fails on the dropped receiver.
    fn stop(&mut self) {
        if let Some(serving) = self.serving.take() {
            let Serving {
                mut child,
                requests,
                answers,
                reader,
            } = serving;
            drop(requests);
            let _ = child.kill();
            let _ = child.wait();
            drop(answers);
            if reader.is_finished() {
                let _ = reader.join();
            }
        }
    }

    /// `asked` sends `request` as one line and reads one answer line.
    ///
    /// # Errors
    ///
    /// If `self.serving` is `None`, `asked` returns a tool-failure refusal immediately. `asked`
    /// stops the child and returns that refusal on a write or read failure, an answer timeout
    /// (`self.limit`), EOF before an answer, or a malformed reply. A valid reply is a JSON object
    /// containing exactly one of `returned` (any value) and `raised` (an object). `asked` returns
    /// the runner's error for `raised`: [`Error::Os`], [`Error::Key`], [`Error::Index`],
    /// [`Error::Value`], [`Error::Runtime`] or [`Error::Type`] by its `kind`, where
    /// `AttributeError` is [`Error::Type`] and `other` is a tool-failure refusal.
    fn asked(&mut self, request: Object) -> Result<Value, Error> {
        let Some(serving) = self.serving.as_mut() else {
            return Err(failed("the runner's child was stopped".to_owned()));
        };
        let mut line = json::line(&Value::Object(request));
        line.push('\n');
        let sent = serving
            .requests
            .write_all(line.as_bytes())
            .and_then(|()| serving.requests.flush());
        let answer = match sent {
            Err(error) => Err(failed(format!(
                "the runner's child takes no request: {error}"
            ))),
            Ok(()) => match serving.answers.recv_timeout(self.limit) {
                Ok(Ok(answer)) => Ok(answer),
                Ok(Err(error)) => Err(failed(format!(
                    "the runner's child cannot be read: {error}"
                ))),
                Err(RecvTimeoutError::Timeout) => Err(failed(format!(
                    "the runner's child gave no answer within {} seconds",
                    self.limit.as_secs()
                ))),
                Err(RecvTimeoutError::Disconnected) => Err(failed(
                    "the runner's child ended without an answer".to_owned(),
                )),
            },
        };
        let answer = match answer {
            Ok(answer) => answer,
            Err(error) => {
                self.stop();
                return Err(error);
            }
        };
        let parsed = match json::parse(&answer) {
            Ok(Value::Object(mut reply)) => {
                match (reply.remove("returned"), reply.remove("raised")) {
                    (Some(returned), None) => Some(Ok(returned)),
                    (None, Some(Value::Object(raised))) => Some(Err(raised)),
                    _ => None,
                }
            }
            _ => None,
        };
        let Some(parsed) = parsed else {
            self.stop();
            return Err(failed(
                "the runner's child gave an answer of another form".to_owned(),
            ));
        };
        parsed.map_err(|raised| {
            let text = |key: &str| match raised.get(key) {
                Some(Value::String(text)) => text.to_string(),
                _ => String::new(),
            };
            let sentence = text("sentence");
            match text("kind").as_str() {
                "Unloaded" => failed(sentence),
                "OSError" => Error::Os(io::Error::other(sentence)),
                "KeyError" => Error::Key(sentence),
                "IndexError" => Error::Index(sentence),
                "ValueError" => Error::Value(sentence),
                "TypeError" | "AttributeError" => Error::Type(sentence),
                "RuntimeError" => Error::Runtime(sentence),
                _ => failed(format!(
                    "the runner raised an error of another class: {sentence}"
                )),
            }
        })
    }

    fn request(word: &str, case: Option<&str>) -> Object {
        let mut request = Object::new();
        request.insert("word", Value::String(Text::from(word)));
        if let Some(case) = case {
            request.insert("case", Value::String(Text::from(case)));
        }
        request
    }

    /// The runner's `CONSTANTS`, `REPLAY_TRACES`, `REPLAY_ACTIONS`, `SAMPLES` and `WITNESSES`, as
    /// one object under those names.
    pub fn constants(&mut self) -> Result<Value, Error> {
        self.asked(Self::request("constants", None))
    }

    /// The argv the runner gives the case `name` for the Quint path `quint`, the case directory
    /// `directory` and `port`.
    pub fn command(
        &mut self,
        name: &str,
        quint: &Text,
        directory: &Text,
        port: Option<u16>,
    ) -> Result<Value, Error> {
        let mut request = Self::request("command", Some(name));
        request.insert("quint", Value::String(quint.clone()));
        request.insert("directory", Value::String(directory.clone()));
        let port = port.map_or(Value::Null, |port| {
            Value::Integer(Integer::from(u64::from(port)))
        });
        request.insert("port", port);
        self.asked(request)
    }

    /// One object with `constants`, the constants the case `name` runs under, and `replays`,
    /// whether the case replays committed traces.
    pub fn case(&mut self, name: &str) -> Result<Value, Error> {
        self.asked(Self::request("case", Some(name)))
    }

    /// The texts the case `name` checks, each a pair of its file name and its text, in the
    /// runner's order.
    pub fn inputs(&mut self, name: &str) -> Result<Value, Error> {
        self.asked(Self::request("inputs", Some(name)))
    }

    /// One object with `properties`, the sorted names the runner checks for `model` in a passing
    /// case on committed text, and `sha256`, the digest of the model's bytes read; or one object
    /// with `unreadable`, the sentence of the bounded reader for the model or for a committed file
    /// a case's copy is compared with.
    pub fn properties(&mut self, model: &str) -> Result<Value, Error> {
        let mut request = Self::request("properties", None);
        request.insert("model", Value::String(Text::from(model)));
        self.asked(request)
    }

    /// The facts the runner reads from `log` for the case `name` and the exit status `returncode`.
    pub fn judge(&mut self, name: &str, log: &str, returncode: &Integer) -> Result<Value, Error> {
        let mut request = Self::request("judge", Some(name));
        request.insert("log", Value::String(Text::from(log)));
        request.insert("returncode", Value::Integer(returncode.clone()));
        self.asked(request)
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        self.stop();
    }
}
