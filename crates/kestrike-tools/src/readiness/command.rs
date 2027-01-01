//! One library entry serves the readiness record's commands `check`, `judge`, `decide`, `pin` and
//! `digest`. [`command`] parses its arguments before any read. `check` reads and parses the record
//! ahead of the committed context, then checks the record against that context; `judge` reads the
//! owning judges' script files, the record, the context and the inputs file in that order, holds the
//! checkout to the inputs' revision and writes the receipt to standard output or to `--output`;
//! `decide` reads the files of a wave, judges the inputs as `judge` does and writes the wave's
//! decision files, or refuses: it takes the record of the checkout alone and has no `--record`;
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
use std::time::{SystemTime, UNIX_EPOCH};

use super::decide::{self, Asked, NAMES};
use super::{
    Adapters, CONFIRMS, Caller, Committed, DEFERRED, GAMEDAY_JUDGES, INPUT_LIMIT, OwningJudges,
    PINS, RECORD_LIMIT, SUBJECT, check, checkout_commit, context, entry_digest, guard_output,
    modified_files, pinned, pinned_files, stored_bytes,
};
use crate::acceptance::{self, Digests, ExistingJudges, IMAGE, LANE_TIMEOUT, LaneAdapter, QUINT};
use crate::args::{Check, Commands, Kind, Opt, Parsed, Prefixes, Reader, Values, Word, any};
use crate::environ::Environ;
use crate::hardware_lane::{profile_lane, registry_rows};
use crate::hit_gate::{self, Form, MANIFEST, OBLIGATIONS, Refusal, Watch};
use crate::hook::LAUNCHER;
use crate::host_stop::{Disk, RecordFiles};
use crate::json::{self, Object, Value};
use crate::judges;
use crate::measurement_frame::{COMMIT, RECORDS_PATH, Sources, checkout_sources, unresolved};
use crate::paths;
use crate::plants::files::strerror;
use crate::python::{self, hexdigest};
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
    pub judges: [(&'static str, &'static str); 10],
    /// The game-day judge's key.
    pub tool: &'static str,
}

/// The owning judges of a receipt of `judge`.
pub const OWNING: OwningKeys = OwningKeys {
    judges: [
        (ACCEPTANCE, "acceptance"),
        ("control-text", "control_text"),
        ("hardware-lane", "hardware_lane"),
        (HIT_GATE, "hit_gate"),
        ("measurement-frame", "measurement_frame"),
        ("recovery-packages", "recovery_packages"),
        ("reproduce-test", "test_run"),
        ("select-tests", "selector"),
        ("sizing-worksheet", "sizing_worksheet"),
        ("verify-receipts", "verify_receipts"),
    ],
    tool: gameday_judge::NAME,
};

const USAGE: &str = "usage: readiness [-h] {check,judge,pin,digest,decide} ...";
const HELP: &str = concat!(
    "usage: readiness [-h] {check,judge,pin,digest,decide} ...\n\n",
    "Check the failover readiness record, judge its evidence and write its pins.\n\n",
    "positional arguments:\n",
    "  {check,judge,pin,digest,decide}\n\n",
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

const DECIDE_USAGE: &str = concat!(
    "usage: readiness decide [-h] --inputs INPUTS --receipt RECEIPT\n",
    "                        --release RELEASE --build-record BUILD_RECORD\n",
    "                        (--rollback-release RELEASE --rollback-until SECONDS | --no-way-back)\n",
    "                        --zone ZONE --color COLOR --launch-agent NAME --change-author NAME\n",
    "                        --until SECONDS --output DIRECTORY",
);
const DECIDE_HELP: &str = concat!(
    "usage: readiness decide [-h] --inputs INPUTS --receipt RECEIPT\n",
    "                        --release RELEASE --build-record BUILD_RECORD\n",
    "                        (--rollback-release RELEASE --rollback-until SECONDS | --no-way-back)\n",
    "                        --zone ZONE --color COLOR --launch-agent NAME --change-author NAME\n",
    "                        --until SECONDS --output DIRECTORY\n\n",
    "Judge the inputs again and write the wave's two decision files, or refuse and write none.\n\n",
    "optional arguments:\n",
    "  -h, --help                    show this help message and exit\n",
    "  --inputs INPUTS               the inputs file of `judge`, of today's UTC date\n",
    "  --receipt RECEIPT             the receipt that `judge` gave for these inputs today\n",
    "  --release RELEASE             the text of the release that the wave starts\n",
    "  --build-record BUILD_RECORD   the record that `build-record write` made of the release's build\n",
    "  --rollback-release RELEASE    the text of the release that a rollback returns to\n",
    "  --rollback-until SECONDS      the end of the rollback decision, in seconds since 1970\n",
    "  --no-way-back                 the release has no way back, and the start decision says `none`\n",
    "  --zone ZONE                   the number of the wave's zone\n",
    "  --color COLOR                 the color that the wave starts\n",
    "  --launch-agent NAME           who takes the decision, the record's launch role\n",
    "  --change-author NAME          who wrote the change that the release brings\n",
    "  --until SECONDS               the end of the start decision, in seconds since 1970\n",
    "  --output DIRECTORY            where rollback.txt and start.txt are made; neither may stand\n",
);

/// The wall clock in seconds since 1970, or none ahead of that year, at the time of the call.
type Clock<'a> = &'a dyn Fn() -> Option<u64>;

const HELP_ROW: Opt = Opt {
    names: &["-h", "--help"],
    kind: Kind::Help,
};
const RECORD_ROW: Opt = optional(&["--record"]);
const RECORDED: [Opt; 2] = [HELP_ROW, RECORD_ROW];
const JUDGE: [Opt; 4] = [
    HELP_ROW,
    RECORD_ROW,
    required(&["--inputs"], any),
    optional(&["--output"]),
];
const DECIDE: [Opt; 14] = [
    HELP_ROW,
    required(&["--inputs"], any),
    required(&["--receipt"], any),
    required(&["--release"], any),
    required(&["--build-record"], any),
    optional(&["--rollback-release"]),
    Opt {
        names: &["--rollback-until"],
        kind: Kind::Value {
            required: false,
            check: decide::spelled::<u64>,
        },
    },
    Opt {
        names: &["--no-way-back"],
        kind: Kind::Flag,
    },
    required(&["--zone"], decide::spelled::<u16>),
    required(&["--color"], decide::spelled::<u16>),
    required(&["--launch-agent"], decide::named),
    required(&["--change-author"], decide::named),
    required(&["--until"], decide::spelled::<u64>),
    required(&["--output"], decide::printable),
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

const fn required(names: &'static [&'static str], check: Check) -> Opt {
    Opt {
        names,
        kind: Kind::Value {
            required: true,
            check,
        },
    }
}

/// `run` builds the `Sources` of the checkout at `top` from the process's environment and runs
/// [`command`] for `args`, the arguments behind the program's name, with the process's standard output
/// and standard error. Where `top` does not resolve, `run` writes the refusal line to standard error
/// and returns 2 where that write succeeds.
///
/// The caller trusts the checkout at `top`: `check` and `digest` build the lister from it with Cargo
/// and start the lister and Git's listing of the tracked files there, each child
/// under the limit of the `Sources`, counted on [`std::time::Instant`] from the spawn's return to the
/// end of both streams and the exit; `pin` runs in the calling process alone. `judge` starts those
/// children too, the tool `verify-receipts` of this process's image under [`LANE_TIMEOUT`], and
/// Git's children of the checkout's commit and state and the rerun's child with no bound; it checks
/// the hardware manifest's registry rows in the calling process. Where `--output` names a path,
/// `judge` writes its receipt there, and the caller trusts each directory on that path. `decide`
/// starts what `judge` starts and makes its files in the directory that `--output` names. The caller
/// also trusts
/// the record that `--record` names and each directory on the path it resolves to, and keeps every
/// other writer off that record while `pin` runs, since `pin` reads the record and, where a pin
/// changed, replaces it at that resolved path, and [`hit_gate::write_receipt`] resolves that path by
/// name at each step. `pin` resolves the record's links through [`paths`], and `judge` resolves
/// `--output`, the paths its guard names and each evidence path the inputs name the same way. While
/// the call runs, the call is each child's only waiter until the call reaps the child,
/// SIGCHLD stays at its default disposition or at a handler without `SA_NOCLDWAIT`, and SIGPIPE stays
/// ignored.
///
/// `run` hands the wall clock down as the function [`wall`]. `decide` alone calls it, once and behind the
/// judgment, and takes today and a decision's time of issue from that reading.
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
    started(top, args, environ, &wall, &mut out, &mut err)
}

/// The wall clock in whole seconds since 1970, or none where it stands ahead of that year.
fn wall() -> Option<u64> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
    Some(now.as_secs())
}

/// `started` builds the `Sources` of the checkout at `top` over `environ` and runs [`command`], or
/// writes the refusal line of a `top` that does not resolve to `err` ahead of the parse.
fn started(
    top: &Path,
    args: &[OsString],
    environ: Environ,
    clock: Clock<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    match checkout_sources(top, environ) {
        Ok(mut sources) => command(args, &mut sources, clock, out, err),
        Err(error) => refused(err, &unresolved(top, &error)),
    }
}

/// `command` parses `args` before any read and runs the command over `sources`, whose root holds the
/// record where `--record` is absent and every file the context reads. `clock` is the wall clock, which
/// `decide` alone reads. A command's text reaches `out`
/// by one call of `written`, behind every read, check and write. `command` returns 0 behind help or the
/// command's text, the exit of [`ready_exit`] behind a receipt of `judge`, 2 behind a usage text or the
/// refusal line on `err`, and 120 where a write or a flush of `out` or `err` fails.
fn command(
    args: &[OsString],
    sources: &mut Sources,
    clock: Clock<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let words = words();
    let (printed, exit) = match Commands::new(TOOL, USAGE, HELP, &words).parse(args) {
        Parsed::Help(text) => (text, 0),
        Parsed::Refused { code, text } => {
            return written(err, &text).map_or(STREAM_FAILED, |()| code);
        }
        Parsed::Run((word, values)) => match commanded(words[word].word, &values, sources, clock) {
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

/// The tool's words, each with the reader of its options.
fn words() -> [Word<'static>; 5] {
    let reader = |word, usage, help, table| Reader::new(word, usage, help, Prefixes::Select, table);
    [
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
        Word {
            word: "decide",
            reader: reader("readiness decide", DECIDE_USAGE, DECIDE_HELP, &DECIDE),
        },
    ]
}

/// `commanded` returns the output text for `word` with the command's exit.
fn commanded(
    word: &str,
    values: &Values,
    sources: &mut Sources,
    clock: Clock<'_>,
) -> Result<(String, u8), Refusal> {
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
        "judge" => judged(values, &record(), &root, sources, |judgment| {
            answered(values, judgment)
        }),
        "decide" => {
            let asked = Asked::read(values, &root)?;
            judged(values, &root.join(RECORD), &root, sources, |judgment| {
                written_down(values, &asked, clock, judgment).map(done)
            })
        }
        other => unreachable!("the reader returns a word of `command`'s table, not {other}"),
    }
}

/// `checked` reads and parses the record at `given` ahead of the committed context's reads, then
/// returns the report of [`check`] in document order at an indent of one and a line feed: one JSON
/// document, whose `verdict` member holds the verdict. A refusal of [`check`] passes through
/// [`placed`], which adds the place of a runbook index entry's slip as a second line.
///
/// # Errors
///
/// A reservation that fails for the report's text or for its line feed returns
/// [`Refusal::unfit`], which [`command`] writes as the refusal line `readiness: refused: ` with
/// nothing on standard output.
fn checked(given: &Path, root: &Path, sources: &mut Sources) -> Result<String, Refusal> {
    let subject = Text::from(SUBJECT);
    let data = hit_gate::read_file(given, Form::Text, &subject, Some(RECORD_LIMIT))?;
    let record = recovery_packages::parse(&data, &subject)?;
    drop(data);
    let committed = committed(root, sources)?;
    let report = check(&record, &committed, sources, &DEFERRED, &GAMEDAY_JUDGES)
        .map_err(|refusal| placed(refusal, &record, None, &committed))?;
    let mut text = json::try_indented_in_order_by(&Value::Object(report), 1)?;
    text.try_reserve(1).map_err(|_| Refusal::unfit())?;
    text.push('\n');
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

/// `owning_map` returns the map of the receipt's owning judges: each judge key of [`OWNING`] with the
/// build's digest of its module.
fn owning_map() -> Object {
    let mut map = Object::new();
    for (key, module) in OWNING.judges {
        map.insert(key, Value::String(own_digest(module)));
    }
    map
}

fn own_digest(judge: &str) -> Text {
    Text::from(judges::digest(judge).expect("the judge is a judge of the build"))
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

/// What [`judged`] hands the command that asked for the judgment.
struct Judgment<'a> {
    record: &'a Value,
    receipt: &'a Value,
    /// The receipt's text, as [`rendered`] lays it out.
    text: String,
    /// The record's path and the inputs file's.
    named: [PathBuf; 2],
    adapters: &'a Adapters<'a>,
}

/// `judged` judges the inputs that `values` name under the record at `record` and hands the receipt
/// to `answer`, behind every check of the checkout.
fn judged(
    values: &Values,
    record: &Path,
    root: &Path,
    sources: &mut Sources,
    answer: impl FnOnce(Judgment<'_>) -> Result<(String, u8), Refusal>,
) -> Result<(String, u8), Refusal> {
    let watch = Watch::over(root);
    let owning = owning_map();
    let (parsed, record_sha256) = document(record, SUBJECT, Some(RECORD_LIMIT))?;
    let committed = committed(root, sources)?;
    let inputs_path = PathBuf::from(
        values
            .get("--inputs")
            .expect("the reader requires the inputs of a judgment"),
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
    .with_limit(sources.limit())
    .with_blob_limit(sources.blob_limit());
    let mut constants = Constants::new();
    let command = [OsString::from(LAUNCHER[0]), root.join(LAUNCHER[1]).into()];
    let target = root.join("target");
    let registry = |profiles: &Value| registry_rows(root, profiles).map(drop);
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
        image: PathBuf::from(IMAGE),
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
    let revision = revised(&inputs, root, &environ)?;
    let held = |watch: &Watch| match &revision {
        Some(revision) => stored_bytes(root, &environ, revision, &watch.seen()),
        None => Ok(()),
    };
    held(&watch)?;
    let judge_sha256 = own_digest(TOOL);
    let mut again = || Ok(owning_map());
    let mut caller = Caller {
        judge_sha256: &judge_sha256,
        owning: &owning,
        again: &mut again,
        sources,
        deferred: &DEFERRED,
        owners: &GAMEDAY_JUDGES,
        confirms: CONFIRMS,
    };
    let receipt = rd::judge(
        &parsed,
        &inputs,
        &committed,
        &mut judges,
        &record_sha256,
        &inputs_sha256,
        &mut caller,
    );
    let receipt = Value::Object(
        receipt.map_err(|refusal| placed(refusal, &parsed, Some(&inputs), &committed))?,
    );
    held(&watch)?;
    drop(watch);
    answer(Judgment {
        record: &parsed,
        receipt: &receipt,
        text: rendered(&receipt)?,
        named: [record.to_path_buf(), inputs_path],
        adapters: judges.adapters(),
    })
}

/// `answered` is the text and the exit of `judge`: the receipt, or no text behind its write to
/// `--output`.
fn answered(values: &Values, judgment: Judgment<'_>) -> Result<(String, u8), Refusal> {
    let exit = ready_exit(judgment.receipt)?;
    let Some(output) = values
        .get("--output")
        .filter(|output| !output.is_empty() && *output != "--")
    else {
        return Ok((judgment.text, exit));
    };
    published(output, judgment.adapters, &judgment.named, &judgment.text)?;
    Ok((String::new(), exit))
}

/// `written_down` makes the decision files of `asked` from `judgment` in the directory that
/// `--output` names and returns their lines. It opens that directory once, and [`guard_output`] keeps
/// the files of the directory that it holds out of the evidence.
fn written_down(
    values: &Values,
    asked: &Asked,
    clock: Clock<'_>,
    judgment: Judgment<'_>,
) -> Result<String, Refusal> {
    let path = values.get("--output");
    let path = Path::new(path.expect("the reader requires the output of `decide`"));
    let directory = decide::opened(&Disk, path)?;
    let held = Disk.directory_path(&directory).map_err(|error| {
        let why = strerror(&error);
        Refusal::fault(text!(
            "the output directory's own path does not read: ",
            why
        ))
    })?;
    for name in NAMES {
        let file = Text::from_os(held.join(name).as_os_str());
        guard_output(&file, judgment.adapters, &judgment.named)?;
    }
    let (Value::Object(record), Value::Object(receipt)) = (judgment.record, judgment.receipt)
    else {
        unreachable!("the judge gives an object as the receipt of a record that is an object");
    };
    let judged = (record, receipt, judgment.text.as_str());
    decide::issued(&Disk, (&directory, path), asked, judged, clock)
}

/// `placed` adds a second line to `refusal` where the runbook index or the inputs check names the
/// member at fault behind it ([`rd::index_place`], [`rd::inputs_place`]): `readiness: the runbook
/// index: ` or `readiness: the inputs file: ` and the place. `check` passes no `inputs`. A refusal
/// of [`Refusal::unfit`] returns as it came, ahead of both lookups: it names no member to place, and
/// a lookup asks the allocator that has just refused.
fn placed(
    refusal: Refusal,
    record: &Value,
    inputs: Option<&Value>,
    committed: &Committed,
) -> Refusal {
    if refusal.is_unfit() {
        return refusal;
    }
    let indexed = rd::index_place(&refusal, committed).map(|place| ("runbook index", place));
    let found = indexed.or_else(|| {
        let place = rd::inputs_place(&refusal, record, inputs?, committed)?;
        Some(("inputs file", place))
    });
    match found {
        Some((file, place)) => Refusal::refused(text!(
            refusal.sentence(),
            "\n",
            TOOL,
            ": the ",
            file,
            ": ",
            place
        )),
        None => refusal,
    }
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

/// An input `revision` string matching [`COMMIT`] enables the checkout check in `revised` and the
/// stored-entry check in `judged`.
fn revised(inputs: &Value, root: &Path, environ: &Environ) -> Result<Option<String>, Refusal> {
    let named = match inputs {
        Value::Object(inputs) => inputs.get("revision"),
        _ => None,
    };
    let Some(Value::String(named)) = named else {
        return Ok(None);
    };
    if !COMMIT.fullmatch(named) {
        return Ok(None);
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
    if changed.left_out > 0 || !changed.names.is_empty() {
        let mut listed: Vec<String> = Vec::new();
        if !changed.names.is_empty() {
            let names = changed.names.into_iter().map(Value::String).collect();
            listed.push(python::repr(&Value::Array(names)));
        }
        if changed.left_out > 0 {
            listed.push(format!("{} left out of the work tree", changed.left_out));
        }
        return Err(Refusal::refused(text!(
            "tracked files of this checkout differ from commit ",
            head.as_str(),
            " or are hidden from git's comparison: ",
            listed.join(" and "),
            ": judge reads the revision's own bytes"
        )));
    }
    Ok(Some(head))
}

/// `rendered` is the layout of `json.dumps(receipt, indent=1, sort_keys=True, allow_nan=False)`
/// and a line feed.
///
/// # Errors
///
/// A receipt that holds a NaN or an infinity is the fault `Out of range float values are not JSON
/// compliant: ` with the first such float in the layout's order, as [`python::repr_float`] writes
/// it. For a receipt of finite floats, a reservation that fails in [`hit_gate::render`] returns
/// [`Refusal::unfit`]: [`judged`] passes it on ahead of the write to `--output`, and [`command`]
/// writes it as the refusal line `readiness: refused: ` with nothing on standard output.
fn rendered(receipt: &Value) -> Result<String, Refusal> {
    if let Some(number) = non_finite(receipt) {
        return Err(Refusal::fault(text!(
            "Out of range float values are not JSON compliant: ",
            python::repr_float(number)
        )));
    }
    hit_gate::render(receipt)
}

/// `non_finite` returns the first NaN or infinity in `value` in sorted layout order: an object's
/// members by key and an array's items in place.
fn non_finite(value: &Value) -> Option<f64> {
    match value {
        Value::Float(number) if !number.is_finite() => Some(*number),
        Value::Array(items) => items.iter().find_map(non_finite),
        Value::Object(members) => members
            .iter()
            .filter_map(|(key, member)| non_finite(member).map(|number| (key, number)))
            .min_by(|left, right| left.0.cmp(right.0))
            .map(|(_, number)| number),
        _ => None,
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
/// The line of [`Refusal::unfit`] is fixed text, for which `refused` itself asks nothing of the
/// allocator; every other line is formatted.
fn refused(err: &mut dyn Write, refusal: &Refusal) -> u8 {
    let wrote = if refusal.is_unfit() {
        written(err, "readiness: refused: \n")
    } else {
        written(err, &format!("{TOOL}: refused: {refusal}\n"))
    };
    wrote.map_or(STREAM_FAILED, |()| 2)
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
