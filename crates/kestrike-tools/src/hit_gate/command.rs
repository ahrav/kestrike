//! One library entry serves the hit gate's commands `check`, `schedule` and `judge`. [`run`] parses its
//! arguments before any file read. A help request writes its help text and returns, and a usage
//! fault writes its refusal and returns. For arguments that parse, `run` reads the manifest and the
//! catalog, then the command's own inputs, ends at the first refused read with its refusal, and
//! writes its result once, after every read and check: `judge`'s receipt to its `--output`, or else
//! the command's text to standard output. [`run`] returns 0, 1, 2 or 120.

use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};

use super::admission::{Held, Reads};
use super::binding::object;
use super::cell::{member, section};
use super::documents::{obligation_ids_using, read_document_using};
use super::judgment::judge_using;
use super::parse::{parse_command, parse_command_unique};
use super::{
    Counts, Form, MANIFEST, OBLIGATIONS, ObligationIds, Refusal, campaign_id, campaign_seed, check,
    declared_cells, read_file, render, revisions, schedule, write_receipt,
};
use crate::args::{
    Commands, Kind, Opt, Parsed, Prefixes, Reader, Values, Word, any, integer, integer_check,
};
use crate::hardware_lane::{self, judge_profile};
use crate::json::{self, Integer, Object, Value};
use crate::judges;
use crate::python;
use crate::stream::Unbuffered;
use crate::text::{Text, text};

const TOOL: &str = "hit-gate";
const STREAM_FAILED: u8 = 120;

const HELP: &str = concat!(
    "usage: hit-gate [-h] {check,schedule,judge} ...\n\n",
    "Judge the open-loop hit-latency qualification.\n\n",
    "positional arguments:\n",
    "  {check,schedule,judge}\n\n",
    "optional arguments:\n",
    "  -h, --help            show this help message and exit\n",
);
const CHECK_HELP: &str = concat!(
    "usage: hit-gate check [-h] [--manifest MANIFEST] [--obligations OBLIGATIONS]\n\n",
    "optional arguments:\n",
    "  -h, --help            show this help message and exit\n",
    "  --manifest MANIFEST\n",
    "  --obligations OBLIGATIONS\n",
);
const SCHEDULE_HELP: &str = concat!(
    "usage: hit-gate schedule [-h] [--manifest MANIFEST] [--obligations OBLIGATIONS] ",
    "--main MAIN --candidate CANDIDATE --workload WORKLOAD --phase PHASE [--permille PERMILLE]\n\n",
    "optional arguments:\n",
    "  -h, --help            show this help message and exit\n",
    "  --manifest MANIFEST\n",
    "  --obligations OBLIGATIONS\n",
    "  --main MAIN\n",
    "  --candidate CANDIDATE\n",
    "  --workload WORKLOAD\n",
    "  --phase PHASE\n",
    "  --permille PERMILLE\n",
);
const JUDGE_HELP: &str = concat!(
    "usage: hit-gate judge [-h] [--manifest MANIFEST] [--obligations OBLIGATIONS] ",
    "--campaign CAMPAIGN [--output OUTPUT]\n\n",
    "optional arguments:\n",
    "  -h, --help            show this help message and exit\n",
    "  --manifest MANIFEST\n",
    "  --obligations OBLIGATIONS\n",
    "  --campaign CAMPAIGN\n",
    "  --output OUTPUT\n",
);

const HELP_ROW: Opt = Opt {
    names: &["-h", "--help"],
    kind: Kind::Help,
};
const CHECK: [Opt; 3] = [
    HELP_ROW,
    value(&["--manifest"], false),
    value(&["--obligations"], false),
];
const SCHEDULE: [Opt; 8] = [
    HELP_ROW,
    value(&["--manifest"], false),
    value(&["--obligations"], false),
    value(&["--main"], true),
    value(&["--candidate"], true),
    value(&["--workload"], true),
    value(&["--phase"], true),
    Opt {
        names: &["--permille"],
        kind: Kind::Value {
            required: false,
            check: share_argument,
        },
    },
];
const JUDGE: [Opt; 5] = [
    HELP_ROW,
    value(&["--manifest"], false),
    value(&["--obligations"], false),
    value(&["--campaign"], true),
    value(&["--output"], false),
];

const fn value(names: &'static [&'static str], required: bool) -> Opt {
    Opt {
        names,
        kind: Kind::Value {
            required,
            check: any,
        },
    }
}

fn share_argument(value: &Text) -> Result<(), String> {
    if *value == "--" {
        Ok(())
    } else {
        integer_check(value)
    }
}

fn word(
    word: &'static str,
    tool: &'static str,
    help: &'static str,
    options: &'static [Opt],
) -> Word<'static> {
    Word {
        word,
        reader: Reader::new(tool, usage(help), help, Prefixes::Select, options),
    }
}

fn usage(help: &str) -> &str {
    help.split_once("\n\n").map_or(help, |(usage, _)| usage)
}

/// `run` parses `args`, the arguments behind the program's name, and runs the command with the process's
/// standard output and standard error. `run` opens argument-supplied paths as given; the manifest and
/// the catalog that no argument names stand under `top`. `judge` writes its receipt to the file an
/// `--output` names that is neither empty nor exactly `--`, and `run` returns the command's exit.
///
/// A write of a standard stream past the soft file size limit returns `EFBIG` where the process
/// catches SIGXFSZ with the handler of [`crate::stream::catch_file_size_signal`], and `run` returns
/// 120; under SIGXFSZ's default action that write ends the process. The Rust runtime opens
/// `/dev/null` for a standard stream closed at the process's start, so `run` writes that stream's
/// text there and returns the command's exit. An attached `--`, as in `--main=--`, is the value
/// `--`, and `-h=` is a usage fault with exit 2.
///
/// `run` writes each stream's text as its UTF-8 bytes. Each help text is fixed whatever the
/// terminal's width: each usage, the description and each option's help stand on a line of their own.
pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let (stdout, stderr) = (io::stdout(), io::stderr());
    command(
        top,
        args,
        &mut Unbuffered(stdout.as_fd()),
        &mut Unbuffered(stderr.as_fd()),
    )
}

/// `command` parses `args` and, for `Parsed::Run`, hands the command's word and values to
/// `commanded`. Help goes to `out` with exit 0, and a usage text to `err` with the reader's code. The
/// command's text reaches `out` by one call of `written` once `commanded` returns, and `command`
/// returns the command's exit. A refusal from `commanded` is the refusal line on `err` with exit 2,
/// and `out` stays untouched. A failed write to `out` puts its error on `err`; a failed write to either
/// stream returns 120.
fn command(top: &Path, args: &[OsString], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let words = [
        word("check", "hit-gate check", CHECK_HELP, &CHECK),
        word("schedule", "hit-gate schedule", SCHEDULE_HELP, &SCHEDULE),
        word("judge", "hit-gate judge", JUDGE_HELP, &JUDGE),
    ];
    let (printed, exit) = match Commands::new(TOOL, usage(HELP), HELP, &words).parse(args) {
        Parsed::Help(text) => (text, 0),
        Parsed::Refused { code, text } => {
            return written(err, &text).map_or(STREAM_FAILED, |()| code);
        }
        Parsed::Run((word, values)) => match commanded(top, words[word].word, &values) {
            Ok(done) => done,
            Err(refusal) => return refused(err, &refusal),
        },
    };
    if printed.is_empty() {
        return exit;
    }
    match written(out, &printed) {
        Ok(()) => exit,
        Err(error) => {
            let line = format!("{TOOL}: standard output: {error}\n");
            let _ = written(err, &line);
            STREAM_FAILED
        }
    }
}

/// `commanded` reads the manifest, then the catalog, at the paths `values` names or at the defaults
/// under `top`, and returns the text for `out` and the exit of the command `word`. A reservation that
/// fails while a document is parsed or the text of `check` or `judge` is written returns
/// [`Refusal::unfit`], so the refusal line reads `hit-gate: refused: `.
fn commanded(top: &Path, word: &str, values: &Values) -> Result<(String, u8), Refusal> {
    let manifest =
        argument_path(values.get("--manifest"), "manifest")?.unwrap_or_else(|| top.join(MANIFEST));
    let (document, digest) = read_document_using(&manifest, Form::Text, parse_command)?;
    let catalog = argument_path(values.get("--obligations"), "catalog")?
        .unwrap_or_else(|| top.join(OBLIGATIONS));
    let ids = obligation_ids_using(&catalog, Form::Text, parse_command)?;
    match word {
        "check" => Ok((checked(&document, &ids)?, 0)),
        "schedule" => Ok((scheduled(values, &document, &Text::from(digest), &ids)?, 0)),
        "judge" => judged(values, &manifest, &document, &Text::from(digest), &ids),
        other => unreachable!("the reader returns a word of `command`'s table, not {other}"),
    }
}

fn argument_path(value: Option<&OsStr>, what: &str) -> Result<Option<PathBuf>, Refusal> {
    if value == Some(OsStr::new("--")) {
        return Err(Refusal::refused(text!(
            what,
            " [] is unreadable: open: path should be string, bytes or os.PathLike, not list"
        )));
    }
    Ok(value.map(PathBuf::from))
}

fn checked(document: &Value, ids: &ObligationIds) -> Result<String, Refusal> {
    let open = check(document, ids)?;
    let mut printed = Object::new();
    printed.insert(
        "open",
        Value::Array(open.into_iter().map(Value::String).collect()),
    );
    render(&Value::Object(printed))
}

/// `scheduled` reads the qualification, runs the check with its open items dropped, and refuses an
/// undeclared cell, then revisions that are not distinct, then a protocol with a null count, in that
/// order. It returns the campaign line and one line per position of the cell's schedule.
fn scheduled(
    values: &Values,
    document: &Value,
    digest: &Text,
    ids: &ObligationIds,
) -> Result<String, Refusal> {
    let given = |name: &str| Text::from_os(values.get(name).unwrap_or_default());
    let q = qualification(document)?;
    check(document, ids)?;
    let cell_text = |name| {
        let value = given(name);
        (value != "--").then_some(value)
    };
    let (workload, phase) = (cell_text("--workload"), cell_text("--phase"));
    let share = match values.get("--permille") {
        Some(spelled) if spelled == "--" => None,
        Some(spelled) => Some(
            integer(&Text::from_os(spelled)).map_err(|error| Refusal::fault(Text::from(error)))?,
        ),
        None => Some(Integer::from(0_u64)),
    };
    let declared = declared_cells(q)?;
    let no_cell = || {
        let show = |value: Option<&Text>| value.map_or_else(|| "[]".to_owned(), Text::repr);
        Refusal::refused(text!(
            "the qualification declares no cell (",
            show(workload.as_ref()),
            ", ",
            show(phase.as_ref()),
            ", ",
            share
                .as_ref()
                .map_or_else(|| "[]".to_owned(), ToString::to_string),
            ")"
        ))
    };
    let (Some(workload), Some(phase), Some(share)) = (&workload, &phase, &share) else {
        return Err(no_cell());
    };
    if !declared.iter().any(|(name, at, permille)| {
        name == workload && at == phase && Integer::from(*permille) == *share
    }) {
        return Err(no_cell());
    }
    let (main, candidate) = (given("--main"), given("--candidate"));
    if main == "--"
        || candidate == "--"
        || !revisions(
            &Value::String(main.clone()),
            &Value::String(candidate.clone()),
        )
    {
        return Err(Refusal::refused(Text::from(
            "the schedule needs distinct main and candidate revisions",
        )));
    }
    let protocol = section(
        object(q, "manifest.qualification")?,
        "protocol",
        "qualification",
    )?;
    let in_protocol = |key: &str| member(protocol, key, "qualification.protocol");
    let null_blocks = in_protocol("null_blocks")?;
    let blocks = in_protocol("blocks")?;
    let repeats = in_protocol("repeats")?;
    if [null_blocks, blocks, repeats]
        .iter()
        .any(|value| matches!(value, Value::Null))
    {
        return Err(Refusal::refused(Text::from(
            "the protocol declares no block or repeat counts",
        )));
    }
    let seed = campaign_seed(digest, &main, &candidate).ok_or_else(|| {
        Refusal::fault(Text::from(
            "the campaign seed's key holds a lone surrogate, which has no UTF-8 form",
        ))
    })?;
    let counts = Counts {
        null_blocks: count("null_blocks", null_blocks)?,
        blocks: count("blocks", blocks)?,
        repeats: count("repeats", repeats)?,
    };
    let digits = Text::from(share.to_string());
    let positions = schedule(
        &Text::from(seed.to_string()),
        [workload, phase, &digits],
        counts,
    )
    .ok_or_else(|| {
        Refusal::fault(Text::from(
            "the schedule's key of the cell holds a lone surrogate, which has no UTF-8 form",
        ))
    })?;
    let mut head = Object::new();
    head.insert("campaign", Value::String(Text::from(campaign_id(seed))));
    head.insert("seed", Value::Integer(Integer::from(seed)));
    let mut printed = format!("{}\n", json::line(&Value::Object(head)));
    for position in positions {
        let mut line = Object::new();
        line.insert("block", Value::Integer(Integer::from(position.block)));
        line.insert(
            "slot",
            Value::Integer(Integer::from(u64::from(position.slot))),
        );
        line.insert(
            "repeat",
            Value::Integer(Integer::from(u64::from(position.repeat))),
        );
        line.insert("arm", Value::String(Text::from(position.arm.name())));
        line.insert("null", Value::Bool(position.null));
        printed.push_str(&json::line(&Value::Object(line)));
        printed.push('\n');
    }
    Ok(printed)
}

fn qualification(document: &Value) -> Result<&Value, Refusal> {
    member(
        object(document, "the manifest")?,
        "qualification",
        "manifest",
    )
}

/// `count` reads the protocol's member `key`, `value`, as a count that a [`Counts`] field holds.
fn count(key: &str, value: &Value) -> Result<u32, Refusal> {
    match value {
        Value::Integer(integer) => integer.to_string().parse::<u32>().ok(),
        _ => None,
    }
    .ok_or_else(|| {
        Refusal::fault(text!(
            "qualification.protocol.",
            key,
            " is no count from 0 to ",
            u32::MAX.to_string()
        ))
    })
}

/// `judged` reads and parses the campaign, judges it with [`lane`], the command's decoder,
/// [`files_judged`] over the manifest at `manifest` and the hit gate's build-time digest,
/// and returns `(text, exit)`, where [`verdict_exit`] supplies `exit`. `text` is empty after the
/// receipt's write to the path `--output` names, and is the receipt's text where `--output` is absent,
/// empty or exactly `--`.
fn judged(
    values: &Values,
    manifest: &Path,
    document: &Value,
    digest: &Text,
    ids: &ObligationIds,
) -> Result<(String, u8), Refusal> {
    let path = argument_path(values.get("--campaign"), "campaign")?.unwrap_or_default();
    let data = read_file(&path, Form::Text, &Text::from("campaign"), None)?;
    let campaign = parse_command_unique(&data, &text!("campaign ", path.as_path()))?;
    let campaign_sha256 = Text::from(python::hexdigest(&data));
    drop(data);
    let judge_sha256 = judges::digest("hit_gate").ok_or_else(|| {
        Refusal::fault(Text::from(
            "the build holds no digest of the judge hit_gate",
        ))
    })?;
    let held = |profile: &Text, revision: &Text, receipts: &[Value]| {
        files_judged(manifest, profile, revision, receipts)
    };
    let receipt = judge_using(
        document,
        digest,
        ids,
        &campaign,
        (&lane, reads(&held)),
        Some(&campaign_sha256),
        &Text::from(judge_sha256),
    )?;
    drop(campaign);
    let text = render(&receipt)?;
    let exit = verdict_exit(&receipt);
    match values
        .get("--output")
        .filter(|output| !output.is_empty() && *output != "--")
    {
        Some(output) => {
            write_receipt(Path::new(output), &text)?;
            Ok((String::new(), exit))
        }
        None => Ok((text, exit)),
    }
}

/// The command's reads of a run: its own decoder of a receipt and of a sample line, and `held`,
/// by which `judge` credits the receipts its lane credits only beside the files of their run.
fn reads<'r>(held: &'r Held<'r>) -> Reads<'r> {
    Reads {
        decode: parse_command,
        held: Some(held),
    }
}

/// `files_judged` holds the receipts of one run to the files of that run, by the hardware lane's
/// own command `judge`, the public road to the rule that reads the files beside a receipt. It
/// gives that command the manifest at `manifest`, the profile `profile`, the revision `revision`
/// and the receipts' paths `receipts` as the run names them, with no registry check, which the
/// gate's commands do not run. The judge decides and `files_judged` only asks: it returns none
/// where the judge exits 0 with its line of a credit, and every other answer is a reason. The
/// reasons of an uncredited profile stand as the judge's line joins them. A manifest or a
/// receipt that the judge rejects where the gate read it, as a manifest that is gone or one
/// that declares no such profile, stands behind the words `the hardware lane's judge rejects
/// the run`, and whatever else keeps the judge from an answer, a name or a path that holds a
/// lone surrogate, which no argument encodes, among them, stands behind the words `the hardware
/// lane's judge gave no judgment of the run`. The judge reads the manifest and each receipt
/// again by its path, so the importer holds the bytes it decoded to the file it finds behind
/// the judge's answer, and its caller trusts each receipt's directory and the directory
/// `observer` beside it as the judge's caller does.
fn files_judged(
    manifest: &Path,
    profile: &Text,
    revision: &Text,
    receipts: &[Value],
) -> Option<Text> {
    let unjudged = |cause: &str| {
        Some(text!(
            "the hardware lane's judge gave no judgment of the run: ",
            cause
        ))
    };
    let attached = |option: &str, value: &OsStr| {
        let mut argument = OsString::from(option);
        argument.push(value);
        argument
    };
    let named = [("--profile=", profile), ("--revision=", revision)];
    let named = named.map(|(option, value)| Some(attached(option, &value.to_os()?)));
    let paths = receipts.iter().map(|receipt| match receipt {
        Value::String(path) => path.to_os(),
        _ => None,
    });
    let arguments: Option<Vec<OsString>> = [Some(attached("--manifest=", manifest.as_os_str()))]
        .into_iter()
        .chain(named)
        .chain([Some(OsString::from("--"))])
        .chain(paths)
        .collect();
    let Some(arguments) = arguments else {
        return unjudged("a name or a receipt's path of the run holds a lone surrogate");
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let unasked = || Err::<String, _>("the gate names the revision of each run");
    let code = hardware_lane::judge(
        Path::new(""),
        &arguments,
        |_: &Value| Ok::<(), std::convert::Infallible>(()),
        unasked,
        &mut out,
        &mut err,
    );
    let line = String::from_utf8_lossy(&out);
    let line = line.strip_suffix('\n').unwrap_or(&line);
    match code {
        Ok(0) if line.contains(": credited on platform row ") => None,
        Ok(1) => match line.split_once(": not credited: ") {
            Some((_, reasons)) => Some(Text::from(reasons)),
            None => unjudged(line),
        },
        Ok(2) => match line.strip_prefix("rejected input: ") {
            Some(sentence) => Some(text!(
                "the hardware lane's judge rejects the run: ",
                sentence
            )),
            None => unjudged(String::from_utf8_lossy(&err).trim_end()),
        },
        Ok(_) => unjudged(line),
        Err(error) => unjudged(&error.to_string()),
    }
}

/// `lane` judges a profile's receipts with [`judge_profile`] under the revision the gate names.
fn lane(
    platforms: &Value,
    profile_name: &Text,
    profile: &Value,
    receipts: &[Value],
    manifest_sha256: &Text,
    revision: &Text,
) -> Result<Vec<Text>, Text> {
    judge_profile(
        platforms,
        profile_name,
        profile,
        receipts,
        manifest_sha256,
        Some(revision),
    )
}

fn verdict_exit(receipt: &Value) -> u8 {
    match receipt {
        Value::Object(members)
            if members.get("verdict") == Some(&Value::String(Text::from("pass"))) =>
        {
            0
        }
        _ => 1,
    }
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
        written(err, "hit-gate: refused: \n")
    } else {
        written(err, &format!("{TOOL}: refused: {refusal}\n"))
    };
    wrote.map_or(STREAM_FAILED, |()| 2)
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
