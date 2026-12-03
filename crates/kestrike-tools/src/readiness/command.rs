//! One library entry serves the readiness record's commands `check`, `judge`, `pin` and `digest`.
//! [`command`] parses its arguments before any read. `check` reads and parses the record ahead of
//! the committed context, then checks the record against that context; `judge` reads the owning
//! judges' script files, the record, the context and the inputs file in that order, holds the
//! checkout to the inputs' revision and writes the receipt to standard output or to `--output`;
//! `pin` reads the record at its resolved path, then the pinned files, and writes the record where a
//! pin changed; `digest` prints the digest a rehearsal records for one runbook. Every path that a
//! default or the context names stands under the root of the `Sources`. The entry writes each
//! command's text once, behind every read and check, and returns 0, 1, 2 or 120.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::{
    Adapters, CONFIRMS, Caller, Committed, DEFERRED, GAMEDAY_JUDGES, INPUT_LIMIT, OwningJudges,
    PINS, RECORD_LIMIT, SUBJECT, check, checkout_commit, context, entry_digest, guard_output,
    modified_files, pinned, pinned_files,
};
use crate::acceptance::{self, Digests, ExistingJudges, LANE_TIMEOUT, LaneAdapter, QUINT};
use crate::args::{Commands, Kind, Opt, Parsed, Prefixes, Reader, Values, Word, any};
use crate::environ::Environ;
use crate::hardware_lane::{self, profile_lane};
use crate::hit_gate::{self, Form, MANIFEST, OBLIGATIONS, Refusal};
use crate::hook::LAUNCHER;
use crate::json::{self, Object, Value};
use crate::judges;
use crate::measurement_frame::child::{Ended, output_within};
use crate::measurement_frame::{COMMIT, RECORDS_PATH, Sources, checkout_sources, unresolved};
use crate::paths;
use crate::plants::files::strerror;
use crate::python::{self, hexdigest, returncode};
use crate::readiness as rd;
use crate::recovery_packages;
use crate::sizing_worksheet::{COUNTS, Constants, WORKSHEET};
use crate::stream::Unbuffered;
use crate::text::{Text, text};
use crate::tools::gameday_judge;

const TOOL: &str = "readiness";
const STREAM_FAILED: u8 = 120;

/// The command reads the record at this path below the root when the caller omits `--record`.
pub const RECORD: &str = "verification/readiness/failover.json";

/// The acceptance judge's key among the receipt's owning judges.
pub const ACCEPTANCE: &str = "acceptance";

/// The hit gate's key among the receipt's owning judges.
pub const HIT_GATE: &str = "hit-gate";

/// The keys of the receipt's owning judges, each the name of a judge whose digest a receipt of
/// `judge` states.
#[derive(Clone, Copy, Debug)]
pub struct OwningKeys {
    /// Each pair holds a receipt key and the name of the module of [`crate::judges::NAMES`] that the
    /// key stands for, in that order.
    pub judges: [(&'static str, &'static str); 7],
    /// Each key names the file `scripts/<key>`.
    pub scripts: [&'static str; 4],
    /// The game-day judge's key.
    pub tool: &'static str,
}

/// The owning judges of a receipt of `judge`.
pub const OWNING: OwningKeys = OwningKeys {
    judges: [
        (ACCEPTANCE, "acceptance"),
        ("hardware-lane", "hardware_lane"),
        (HIT_GATE, "hit_gate"),
        ("measurement-frame", "measurement_frame"),
        ("recovery-packages", "recovery_packages"),
        ("select-tests", "selector"),
        ("sizing-worksheet", "sizing_worksheet"),
    ],
    scripts: [
        "verify-receipts.py",
        "hardware-lane.py",
        "reproduce-test.py",
        "select-tests.py",
    ],
    tool: gameday_judge::NAME,
};

const USAGE: &str = "usage: readiness [-h] {check,judge,pin,digest} ...";
const HELP: &str = concat!(
    "usage: readiness [-h] {check,judge,pin,digest} ...\n\n",
    "Check the failover readiness record, judge its evidence and write its pins.\n\n",
    "positional arguments:\n",
    "  {check,judge,pin,digest}\n\n",
    "optional arguments:\n",
    "  -h, --help            show this help message and exit\n",
);
const CHECK_USAGE: &str = "usage: readiness check [-h] [--record RECORD]";
const CHECK_HELP: &str = concat!(
    "usage: readiness check [-h] [--record RECORD]\n\n",
    "optional arguments:\n",
    "  -h, --help       show this help message and exit\n",
    "  --record RECORD\n",
);
const PIN_USAGE: &str = "usage: readiness pin [-h] [--record RECORD]";
const PIN_HELP: &str = concat!(
    "usage: readiness pin [-h] [--record RECORD]\n\n",
    "optional arguments:\n",
    "  -h, --help       show this help message and exit\n",
    "  --record RECORD\n",
);
const JUDGE_USAGE: &str =
    "usage: readiness judge [-h] [--record RECORD] --inputs INPUTS [--output OUTPUT]";
const JUDGE_HELP: &str = concat!(
    "usage: readiness judge [-h] [--record RECORD] --inputs INPUTS [--output OUTPUT]\n\n",
    "optional arguments:\n",
    "  -h, --help       show this help message and exit\n",
    "  --record RECORD\n",
    "  --inputs INPUTS\n",
    "  --output OUTPUT\n",
);
const DIGEST_USAGE: &str = "usage: readiness digest [-h] runbook";
const DIGEST_HELP: &str = concat!(
    "usage: readiness digest [-h] runbook\n\n",
    "positional arguments:\n",
    "  runbook\n\n",
    "optional arguments:\n",
    "  -h, --help  show this help message and exit\n",
);

const HELP_ROW: Opt = Opt {
    names: &["-h", "--help"],
    kind: Kind::Help,
};
const RECORD_ROW: Opt = optional(&["--record"]);
const RECORDED: [Opt; 2] = [HELP_ROW, RECORD_ROW];
const JUDGE: [Opt; 4] = [
    HELP_ROW,
    RECORD_ROW,
    Opt {
        names: &["--inputs"],
        kind: Kind::Value {
            required: true,
            check: any,
        },
    },
    optional(&["--output"]),
];
const DIGEST: [Opt; 2] = [
    HELP_ROW,
    Opt {
        names: &["runbook"],
        kind: Kind::Positional,
    },
];

const fn optional(names: &'static [&'static str]) -> Opt {
    Opt {
        names,
        kind: Kind::Value {
            required: false,
            check: any,
        },
    }
}

/// `run` builds the `Sources` of the checkout at `top` from the process's environment and runs
/// [`command`] for `args`, the arguments behind the program's name, with the process's standard output
/// and standard error. Where `top` does not resolve, `run` writes the refusal line to standard error
/// and returns 2 where that write succeeds.
///
/// The caller trusts the checkout at `top`: `check` and `digest` build the lister from it with Cargo
/// and start the lister, the Python command and Git's listing of the tracked files there, each child
/// under the limit of the `Sources`, counted on [`std::time::Instant`] from the spawn's return to the
/// end of both streams and the exit; `pin` runs in the calling process alone. `judge` starts those
/// children too, the registry's child of the Python command under the same limit, the receipt
/// verifier under [`LANE_TIMEOUT`], and Git's children of the checkout's commit and state and the
/// rerun's child with no bound. Where `--output` names a path, `judge` writes its receipt there, and
/// the caller trusts each directory on that path. The caller also trusts
/// the record that `--record` names and each directory on the path it resolves to, and keeps every
/// other writer off that record while `pin` runs, since `pin` reads the record and, where a pin
/// changed, replaces it at that resolved path, and [`hit_gate::write_receipt`] resolves that path by
/// name at each step. `pin` resolves the record's links by recursion, one level a link up to
/// [`paths::DEPTH`], on the calling thread's stack, and `judge` resolves `--output`, the paths its
/// guard names and each evidence path the inputs name the same way. The caller runs `run` on a thread
/// whose stack holds [`paths::DEPTH`] levels of that recursion, since a stack overflow ends the
/// process. While the call runs, the call is each child's only waiter until the call reaps the child,
/// SIGCHLD stays at its default disposition or at a handler without `SA_NOCLDWAIT`, and SIGPIPE stays
/// ignored.
///
/// `run` returns 120 when a write to a standard stream returns an error. A write to a standard stream
/// past the soft file size limit returns `EFBIG` where the process catches SIGXFSZ with the handler of
/// [`crate::stream::catch_file_size_signal`]; under SIGXFSZ's default action that write ends the
/// process. The record's write compares the text with that limit before its first byte and refuses a
/// longer text, which `run` reports with exit 2.
pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let (stdout, stderr) = (io::stdout(), io::stderr());
    let (mut out, mut err) = (Unbuffered(stdout.as_fd()), Unbuffered(stderr.as_fd()));
    let environ = std::env::vars_os().collect();
    started(top, args, environ, &mut out, &mut err)
}

/// `started` builds the `Sources` of the checkout at `top` over `environ` and runs [`command`], or
/// writes the refusal line of a `top` that does not resolve to `err` ahead of the parse.
fn started(
    top: &Path,
    args: &[OsString],
    environ: Environ,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    match checkout_sources(top, environ) {
        Ok(mut sources) => command(args, &mut sources, out, err),
        Err(error) => refused(err, &unresolved(top, &error)),
    }
}

/// `command` parses `args` before any read and runs the command over `sources`, whose root holds the
/// record where `--record` is absent and every file the context reads. A command's text reaches `out`
/// by one call of `written`, behind every read, check and write. `command` returns 0 behind help or the
/// command's text, the exit of [`ready_exit`] behind a receipt of `judge`, 2 behind a usage text or the
/// refusal line on `err`, and 120 where a write or a flush of `out` or `err` fails.
fn command(
    args: &[OsString],
    sources: &mut Sources,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let reader = |word, usage, help, table| Reader::new(word, usage, help, Prefixes::Select, table);
    let words = [
        Word {
            word: "check",
            reader: reader("readiness check", CHECK_USAGE, CHECK_HELP, &RECORDED),
        },
        Word {
            word: "judge",
            reader: reader("readiness judge", JUDGE_USAGE, JUDGE_HELP, &JUDGE),
        },
        Word {
            word: "pin",
            reader: reader("readiness pin", PIN_USAGE, PIN_HELP, &RECORDED),
        },
        Word {
            word: "digest",
            reader: reader("readiness digest", DIGEST_USAGE, DIGEST_HELP, &DIGEST),
        },
    ];
    let (printed, exit) = match Commands::new(TOOL, USAGE, HELP, &words).parse(args) {
        Parsed::Help(text) => (text, 0),
        Parsed::Refused { code, text } => {
            return written(err, &text).map_or(STREAM_FAILED, |()| code);
        }
        Parsed::Run((word, values)) => match commanded(words[word].word, &values, sources) {
            Ok(printed) => printed,
            Err(refusal) => return refused(err, &refusal),
        },
    };
    match written(out, &printed) {
        Ok(()) => exit,
        Err(error) => {
            let line = format!("{TOOL}: standard output: {error}\n");
            let _ = written(err, &line);
            STREAM_FAILED
        }
    }
}

/// `commanded` returns the output text for `word` with the command's exit.
fn commanded(word: &str, values: &Values, sources: &mut Sources) -> Result<(String, u8), Refusal> {
    let root = sources.root().to_path_buf();
    let record = || {
        values
            .get("--record")
            .map_or_else(|| root.join(RECORD), PathBuf::from)
    };
    let done = |text| (text, 0);
    match word {
        "check" => checked(&record(), &root, sources).map(done),
        "pin" => pin(&record(), &root).map(done),
        "digest" => {
            let runbook = values
                .get("runbook")
                .expect("the reader requires the runbook of `digest`");
            let digest = entry_digest(&Text::from_os(runbook), &root, sources)?;
            Ok(done(format!("{digest}\n")))
        }
        "judge" => judged(values, &record(), &root, sources),
        other => unreachable!("the reader returns a word of `command`'s table, not {other}"),
    }
}

/// `checked` reads and parses the record at `given` ahead of the committed context's reads, then
/// returns the report of [`check`] in document order at an indent of one, a line feed, the report's
/// `verdict` and a line feed.
fn checked(given: &Path, root: &Path, sources: &mut Sources) -> Result<String, Refusal> {
    let subject = Text::from(SUBJECT);
    let data = hit_gate::read_file(given, Form::Text, &subject, Some(RECORD_LIMIT))?;
    let record = recovery_packages::parse(&data, &subject)?;
    drop(data);
    let committed = committed(root, sources)?;
    let report = check(&record, &committed, sources, &DEFERRED, &GAMEDAY_JUDGES)?;
    let verdict = match report.get("verdict") {
        Some(Value::String(verdict)) => verdict.to_string(),
        _ => return Err(Refusal::fault(text!("the report holds no text verdict"))),
    };
    let mut text = json::indented_in_order_by(&Value::Object(report), 1);
    for piece in ["\n", &verdict, "\n"] {
        text.push_str(piece);
    }
    Ok(text)
}

/// `committed` builds the committed context under `root`: the pinned files, the acceptance context
/// over the manifest, the catalog, the records, the Quint manifest and the sizing worksheet, the
/// Quint manifest's second read, and the acceptance and hit-gate checks.
fn committed(root: &Path, sources: &mut Sources) -> Result<Committed, Refusal> {
    context(
        root,
        || pinned_files(root, &PINS, INPUT_LIMIT),
        || {
            acceptance::context(
                sources,
                &root.join(MANIFEST),
                &root.join(OBLIGATIONS),
                &root.join(RECORDS_PATH),
                &root.join(QUINT),
                &root.join(WORKSHEET),
            )
        },
        || {
            let what = Text::from("Quint manifest");
            hit_gate::read_file(&root.join(QUINT), Form::Path, &what, None)
        },
        acceptance::check,
        hit_gate::check,
    )
}

const SCRIPTS: &str = "scripts";

/// `owning_map` reads each file key of [`OWNING`] as `scripts/<key>` under `root` and returns the map
/// of the receipt's owning judges: each judge key with the build's digest of its module, then each
/// file key with the SHA-256 of the bytes read.
fn owning_map(root: &Path) -> Result<Object, Refusal> {
    let mut map = Object::new();
    for (key, module) in OWNING.judges {
        map.insert(key, Value::String(own_digest(module)));
    }
    for key in OWNING.scripts {
        let path = script(root, key);
        let data = hit_gate::read_file(&path, Form::Path, &Text::from(key), None)?;
        map.insert(key, Value::String(Text::from(hexdigest(&data))));
    }
    Ok(map)
}

fn own_digest(judge: &str) -> Text {
    Text::from(judges::digest(judge).expect("the judge is a judge of the build"))
}

fn script(root: &Path, key: &str) -> PathBuf {
    root.join(SCRIPTS).join(key)
}

/// `digests` gives the acceptance judges the digests `owning` holds under the keys of the packages',
/// the frame's, the hit gate's and the worksheet's judges.
fn digests(owning: &Object) -> Digests {
    let held = |key: &str| match owning.get(key) {
        Some(Value::String(digest)) => digest.clone(),
        _ => unreachable!("the owning map holds a digest under each judge key"),
    };
    Digests {
        packages: held("recovery-packages"),
        frame: held("measurement-frame"),
        hit_gate: held(HIT_GATE),
        worksheet: held("sizing-worksheet"),
    }
}

/// `judged` runs `judge` in eight steps: the owning map, the record, the committed context, the
/// inputs file with the judges, the checkout's revision, [`rd::judge`], the receipt's text and exit,
/// and the write to `--output` where that path is neither empty nor `--`.
fn judged(
    values: &Values,
    record: &Path,
    root: &Path,
    sources: &mut Sources,
) -> Result<(String, u8), Refusal> {
    let owning = owning_map(root)?;
    let (parsed, record_sha256) = document(record, SUBJECT, Some(RECORD_LIMIT))?;
    let committed = committed(root, sources)?;
    let inputs_path = PathBuf::from(
        values
            .get("--inputs")
            .expect("the reader requires the inputs of `judge`"),
    );
    let (inputs, inputs_sha256) = document(&inputs_path, "inputs file", None)?;
    let environ = sources.environ().clone();
    // `Caller` and `ExistingJudges` each hold a `&mut Sources` for the whole judgment, so the
    // acceptance judges get a second one; it carries every setting of `sources` and lists the
    // tracked files again on its first use.
    let mut frame = Sources::new(
        root.to_path_buf(),
        sources.build().to_path_buf(),
        environ.clone(),
    )
    .with_cargo(sources.cargo().to_owned())
    .with_python(sources.python().to_owned())
    .with_limit(sources.limit())
    .with_blob_limit(sources.blob_limit());
    let mut constants = Constants::new();
    let command = [OsString::from(LAUNCHER[0]), root.join(LAUNCHER[1]).into()];
    let target = root.join("target");
    let (python, limit) = (sources.python().to_owned(), sources.limit());
    let registry = |profiles: &Value| registry_rows(&python, &environ, limit, root, profiles);
    let adapters = Adapters::new(
        &committed,
        &profile_lane,
        &owning,
        HIT_GATE,
        &command,
        &target,
        &environ,
    );
    let digests = digests(&owning);
    let adapter = LaneAdapter {
        interpreter: PathBuf::from(&python),
        verifier: script(root, "verify-receipts.py"),
        catalog: root.join(OBLIGATIONS),
        quint: root.join(QUINT),
        top: root.to_path_buf(),
        limit: LANE_TIMEOUT,
        pinned: [Text::new(), Text::new()],
        environ: environ.clone(),
    };
    let mut judges = OwningJudges::new(
        adapters,
        ACCEPTANCE,
        |ctx, log| {
            Box::new(ExistingJudges::new(
                ctx,
                log,
                &mut frame,
                &profile_lane,
                adapter,
                digests,
                &mut constants,
                &COUNTS,
            ))
        },
        &registry,
    );
    revised(&inputs, root, &environ)?;
    let judge_sha256 = own_digest(TOOL);
    let mut again = || owning_map(root);
    let mut caller = Caller {
        judge_sha256: &judge_sha256,
        owning: &owning,
        again: &mut again,
        sources,
        deferred: &DEFERRED,
        owners: &GAMEDAY_JUDGES,
        confirms: CONFIRMS,
    };
    let receipt = Value::Object(rd::judge(
        &parsed,
        &inputs,
        &committed,
        &mut judges,
        &record_sha256,
        &inputs_sha256,
        &mut caller,
    )?);
    let text = rendered(&receipt)?;
    let exit = ready_exit(&receipt)?;
    let Some(output) = values
        .get("--output")
        .filter(|output| !output.is_empty() && *output != "--")
    else {
        return Ok((text, exit));
    };
    let mut named = vec![record.to_path_buf(), inputs_path];
    named.extend(OWNING.scripts.map(|key| script(root, key)));
    published(output, judges.adapters(), &named, &text)?;
    Ok((String::new(), exit))
}

/// The value and its digest come from one read of the file.
fn document(path: &Path, what: &str, limit: Option<u64>) -> Result<(Value, Text), Refusal> {
    let what = Text::from(what);
    let data = hit_gate::read_file(path, Form::Text, &what, limit)?;
    let parsed = recovery_packages::parse(&data, &what)?;
    Ok((parsed, Text::from(hexdigest(&data))))
}

/// `published` writes `text` at `output` behind [`guard_output`] over `named` and the test for an
/// existing entry at the path's pure POSIX form, the path [`hit_gate::write_receipt`] writes. A path
/// with a `..` component goes directly from [`guard_output`] to [`hit_gate::write_receipt`], which
/// refuses the path.
fn published(
    output: &OsStr,
    adapters: &Adapters<'_>,
    named: &[PathBuf],
    text: &str,
) -> Result<(), Refusal> {
    let given = Text::from_os(output);
    guard_output(&given, adapters, named)?;
    // `guard_output` reads the path as given, so a path ending in `/` or `/.` passes it over a
    // regular file or a dangling link that the writer's folded path names.
    let folded = paths::pure_os(output.as_bytes());
    let stepped = folded.split(|byte| *byte == b'/').any(|name| name == b"..");
    if !stepped && fs::symlink_metadata(OsStr::from_bytes(&folded)).is_ok() {
        return Err(Refusal::refused(text!(
            "--output ",
            given.repr(),
            " names an existing entry: the judge creates its receipt and replaces no file"
        )));
    }
    hit_gate::write_receipt(Path::new(output), text)
}

/// `revised` holds the checkout at `root` to the inputs' `revision` where that member is a text
/// that [`COMMIT`] matches whole, and returns `Ok(())` for any other inputs.
fn revised(inputs: &Value, root: &Path, environ: &Environ) -> Result<(), Refusal> {
    let named = match inputs {
        Value::Object(inputs) => inputs.get("revision"),
        _ => None,
    };
    let Some(Value::String(named)) = named else {
        return Ok(());
    };
    if !COMMIT.fullmatch(named) {
        return Ok(());
    }
    let head = checkout_commit(root, environ)?;
    if *named != head.as_str() {
        return Err(Refusal::refused(text!(
            "the inputs name revision ",
            named,
            " and this checkout is at ",
            head.as_str(),
            ": judge runs in a checkout of the revision it judges"
        )));
    }
    let changed = modified_files(root, environ)?;
    if !changed.is_empty() {
        let listed = Value::Array(changed.into_iter().map(Value::String).collect());
        return Err(Refusal::refused(text!(
            "tracked files of this checkout differ from commit ",
            head.as_str(),
            " or are hidden from git's comparison: ",
            python::repr(&listed),
            ": judge reads the revision's own bytes"
        )));
    }
    Ok(())
}

/// `rendered` is the layout of `json.dumps(receipt, indent=1, sort_keys=True, allow_nan=False)`
/// and a line feed.
fn rendered(receipt: &Value) -> Result<String, Refusal> {
    match json::indented_by(receipt, 1) {
        Ok(text) => Ok(text + "\n"),
        Err(number) => Err(Refusal::fault(text!(
            "Out of range float values are not JSON compliant: ",
            python::repr_float(number.value())
        ))),
    }
}

/// `ready_exit` is 0 where Python reads the receipt's `ready` as true and 1 where it reads it as
/// false, and a fault for a receipt without `ready`.
fn ready_exit(receipt: &Value) -> Result<u8, Refusal> {
    let ready = match receipt {
        Value::Object(receipt) => receipt.get("ready"),
        _ => None,
    };
    match ready {
        Some(ready) => Ok(u8::from(!python::truthy(ready))),
        None => Err(Refusal::fault(text!("the receipt holds no member 'ready'"))),
    }
}

const LANE_FILE: &str = "hardware-lane.py";

/// The child's program, run as `<python> -I -B -c REGISTRY <lane file>` with the manifest's
/// `profiles` as JSON on standard input. Ahead of the lane file's load it duplicates descriptor 1 for
/// its reply and points descriptor 1 at descriptor 2. It gives `sys.stdout` and `sys.__stdout__` one
/// stream on descriptor 1 that has the encoding and the error handler of the interpreter's standard
/// output and passes each write to the descriptor at once, so text the lane file writes before it
/// fails stands ahead of the traceback; text written at the interpreter's exit can follow the
/// traceback. What the lane file writes to standard output, and what a child it starts writes to
/// descriptor 1, reaches the child's standard error. The duplicate closes on exec, and a process
/// forked through `os.fork` closes its copy. A line that the lane's own process writes to the
/// duplicate's number makes the reply two lines, which [`registry_rows`] reads as a malformed reply.
/// Where the number is closed or names another file than the one the program duplicated, the
/// program raises `OSError` ahead of its write and exits nonzero. Otherwise it writes one line
/// to the duplicate and exits 0: `{}` where `registry_rows` of the loaded lane file returns,
/// `{"refused": <text>}` where that call raises the lane's `Stop`, and
/// `{"fault": "<class>: <text>"}` where it raises a class of `FAULTS`.
const REGISTRY: &str = r#"import importlib.util, io, json, os, sys
FAULTS = (OSError, ValueError, KeyError, TypeError, AttributeError, IndexError, RecursionError,
          ArithmeticError, MemoryError)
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
profiles = json.loads(sys.stdin.read())
try:
    lane.registry_rows(profiles)
except lane.Stop as error:
    reply = {"refused": str(error)}
except FAULTS as error:
    reply = {"fault": f"{type(error).__name__}: {error}"}
else:
    reply = {}
out = kept.pop()
if not os.path.samestat(os.fstat(out), held):
    raise OSError("the reply's descriptor names another file than the child's standard output")
with os.fdopen(out, "w") as stream:
    stream.write(json.dumps(reply) + "\n")
"#;

/// `registry_rows` checks the hardware lane's registry rows against `profiles`: `python` runs
/// [`REGISTRY`] in `root` with `environ` and `limit`, passing the lane file's path
/// `<root>/scripts/hardware-lane.py`. Each call starts its own child; the caller keeps a check that
/// passed. The limit counts from the spawn's return over the write of the input, the end of both
/// output streams and the child's exit; at the limit the child alone takes SIGKILL and the wait for it
/// has no bound.
///
/// # Errors
///
/// [`hardware_lane::Error::Refused`] with the text of a `refused` reply, and
/// [`hardware_lane::Error::System`] with `the registry's check raised <class>: <text>` for a `fault`
/// reply, naming the child where it fails to start, exceeds `limit`, exits with a nonzero status or
/// returns a malformed reply, and with the error message of [`output_within`], which names the
/// program.
fn registry_rows(
    python: &OsStr,
    environ: &Environ,
    limit: Duration,
    root: &Path,
    profiles: &Value,
) -> Result<(), hardware_lane::Error> {
    let system =
        |sentence: Text| hardware_lane::Error::System(io::Error::other(sentence.to_string()));
    let lane_file = script(root, LANE_FILE);
    let args = [
        OsStr::new("-I"),
        OsStr::new("-B"),
        OsStr::new("-c"),
        OsStr::new(REGISTRY),
        lane_file.as_os_str(),
    ];
    let input = json::text(profiles);
    let ended = output_within(python, &args, root, environ, Some(input.as_bytes()), limit)
        .map_err(|refusal| system(refusal.sentence().clone()))?;
    let output = match ended {
        Ended::Exited(output) => output,
        Ended::Unstarted(error) => {
            return Err(system(text!(
                "the registry's child does not start: ",
                error.to_string()
            )));
        }
        Ended::Passed(_) => {
            return Err(system(text!(
                "the registry's child passed its limit of ",
                limit.as_secs_f64().to_string(),
                " seconds"
            )));
        }
    };
    let code = returncode(output.status);
    if code != 0 {
        let said = String::from_utf8_lossy(&output.stderr);
        let last = said.trim().lines().last().unwrap_or_default().to_owned();
        return Err(system(text!(
            "the registry's child exited ",
            code.to_string(),
            ": ",
            last
        )));
    }
    let unformed = || {
        let reply = String::from_utf8_lossy(&output.stdout);
        system(text!(
            "the registry's child replied ",
            Text::from(reply.as_ref()).repr()
        ))
    };
    let line = std::str::from_utf8(&output.stdout)
        .ok()
        .and_then(|reply| reply.strip_suffix('\n'))
        .filter(|line| !line.contains('\n'))
        .ok_or_else(unformed)?;
    let Ok(Value::Object(reply)) = json::parse_unique(line) else {
        return Err(unformed());
    };
    let mut members = reply.iter();
    match (members.next(), members.next()) {
        (None, _) => Ok(()),
        (Some((key, Value::String(said))), None) if *key == "refused" => {
            Err(hardware_lane::Error::Refused(said.clone()))
        }
        (Some((key, Value::String(said))), None) if *key == "fault" => {
            Err(system(text!("the registry's check raised ", said)))
        }
        _ => Err(unformed()),
    }
}

/// `pin` reads the record at the path that `given` resolves to, then the pinned files under `root`,
/// writes the record at that path where a pin changed, and returns one line for each changed pin in
/// the order that [`pinned`] returns them. If `given` contains a NUL byte, `pin` refuses the path
/// before the resolve, since [`paths::realpath`] walks such a component as a name.
fn pin(given: &Path, root: &Path) -> Result<String, Refusal> {
    let unresolved = |reason: &str| {
        Refusal::refused(text!(
            SUBJECT,
            " ",
            Text::from_os(given.as_os_str()).repr(),
            " does not resolve: ",
            crate::text::escaped(reason)
        ))
    };
    if given.as_os_str().as_bytes().contains(&0) {
        return Err(unresolved("embedded null byte"));
    }
    let path = paths::realpath(given).map_err(|error| unresolved(&strerror(&error)))?;
    let data = hit_gate::read_file(&path, Form::Text, &Text::from(SUBJECT), Some(RECORD_LIMIT))?;
    let (text, changed) = pinned(&data, &pinned_files(root, &PINS, INPUT_LIMIT)?)?;
    if !changed.is_empty() {
        hit_gate::write_receipt(&path, &text)?;
    }
    let mut lines = String::new();
    for (key, digest) in changed {
        let (_, file, _) = PINS
            .iter()
            .find(|(name, ..)| *name == key)
            .expect("each changed pin is a key of PINS");
        lines.push_str(&format!("wrote pin {key}: {digest} of {file}\n"));
    }
    Ok(lines)
}

fn written(stream: &mut dyn Write, text: &str) -> io::Result<()> {
    stream.write_all(text.as_bytes())?;
    stream.flush()
}

/// `refused` writes the refusal line of `refusal` to `err` and returns 2, or 120 where the write fails.
fn refused(err: &mut dyn Write, refusal: &Refusal) -> u8 {
    let line = format!("{TOOL}: refused: {refusal}\n");
    written(err, &line).map_or(STREAM_FAILED, |()| 2)
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
