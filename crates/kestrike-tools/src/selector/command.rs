//! [`run`] reads its first argument as a command word: `check`, `samples`, `inventory`, `registry`,
//! `summaries`, `harness` and `judged` each take their own options, and any other first argument goes to
//! the judge's reader, whose one positional word is `listing` or `run`.
//!
//! `listing` and `run` judge a listing and a run against the declared inventory and write one report: a
//! JSON object of `cfg`, `baseline`, `code`, `verdict`, `credited`, `reason`, `targets`, `policy_gaps`,
//! `module` and `rows`, its keys sorted, on one line of standard output; then `select-tests: <reason>`
//! where the judgment refused, and `select-tests: policy gap: <gap>` for each gap, on standard error. The
//! exit is the report's code. A refusal of a library function gives its code and sentence; a fault gives
//! the code 2, the reason `unexpected <the fault's words>` and empty `targets`. An argument fault writes
//! the usage and `select-tests: error: <words>` to standard error and exits 2; `-h` writes the help. A
//! failed or short write to either stream makes the exit 120.

use std::borrow::Cow;
use std::ffi::OsString;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};

use super::input::read_walked;
use super::inventory::{Documents, declared_with_registry};
use super::judges::join_shares;
use super::summaries::DOC_PREFIX;
use super::{
    CREDITED, Day, EXECUTION_MISMATCH, Error, INVENTORY_MISMATCH, Identities, Inputs, Listing,
    Registry, Reported, Summary, TOOL_FAILURE, ZERO_SELECTION, check_scoped_filter, count,
    custom_harnesses, judge_asan, judge_loom, judge_miri, judge_ordinary, judge_qualified,
    judge_registry, judge_rows, judge_run, judge_scoped, judge_sweep, loom_summaries,
    parse_listing, parse_summaries, read, recorded, runs_custom_harness,
};
use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, any, integer, integer_check};
use crate::json::{self, Integer, Object, Value};
use crate::stream::Unbuffered;
use crate::text::{Text, text};

pub(super) const TOOL: &str = "select-tests";

pub(super) const STREAM_FAILED: u8 = 120;

pub(super) const UNKNOWN_DAY: &str = "the local day is unknown";

pub const INVENTORY: &str = "scripts/test-inventory.json";
pub const REGISTRY: &str = "scripts/test-registry.json";
pub const CATALOG: &str = "verification/obligations.json";

const CFGS: [&str; 7] = [
    "ordinary",
    "loom",
    "miri",
    "miri-sweep",
    "qualified",
    "asan",
    "qemu",
];
const ARCHES: [&str; 2] = ["x86_64", "aarch64"];
const COMMANDS: [&str; 2] = ["listing", "run"];

const USAGE: &str = concat!(
    "usage: select-tests [-h] --cfg\n",
    "                    {ordinary,loom,miri,miri-sweep,qualified,asan,qemu}\n",
    "                    [--module MODULE] [--crate CRATE] [--target TARGET]\n",
    "                    [--arch {x86_64,aarch64}] --list LIST --ignored IGNORED\n",
    "                    [--output OUTPUT] [--outcomes OUTCOMES] [--exit EXIT]\n",
    "                    [--shares TARGET=N] [--today TODAY]\n",
    "                    {listing,run}",
);

const HELP: &str = concat!(
    "usage: select-tests [-h] --cfg\n",
    "                    {ordinary,loom,miri,miri-sweep,qualified,asan,qemu}\n",
    "                    [--module MODULE] [--crate CRATE] [--target TARGET]\n",
    "                    [--arch {x86_64,aarch64}] --list LIST --ignored IGNORED\n",
    "                    [--output OUTPUT] [--outcomes OUTCOMES] [--exit EXIT]\n",
    "                    [--shares TARGET=N] [--today TODAY]\n",
    "                    {listing,run}\n\n",
    "Credit a Rust test run only when it ran the declared inventory.\n\n",
    "positional arguments:\n",
    "  {listing,run}\n\n",
    "optional arguments:\n",
    "  -h, --help            show this help message and exit\n",
    "  --cfg {ordinary,loom,miri,miri-sweep,qualified,asan,qemu}\n",
    "  --module MODULE\n",
    "  --crate CRATE\n",
    "  --target TARGET\n",
    "  --arch {x86_64,aarch64}\n",
    "  --list LIST\n",
    "  --ignored IGNORED\n",
    "  --output OUTPUT\n",
    "  --outcomes OUTCOMES   with run and --cfg ordinary: the directory of the run's\n",
    "                        outcome records, PROGRAM.DIGITS.outcomes, which give\n",
    "                        each libtest program's outcomes in place of the\n",
    "                        lines of OUTPUT\n",
    "  --exit EXIT\n",
    "  --shares TARGET=N     with run and --cfg ordinary, without --outcomes: OUTPUT\n",
    "                        holds N calls of the test target TARGET, each of the\n",
    "                        tests of one share, in the shares' order from 0; a\n",
    "                        test's share is the last byte of the SHA-256 of its\n",
    "                        name, modulo N, which is 2 to 256; TARGET is no doc:\n",
    "                        target; the calls run one build, of which the judge\n",
    "                        compares the path alone; and EXIT is 0 only where\n",
    "                        each call of the run ended 0\n",
    "  --today TODAY\n\n",
    "The commands check, samples, sections, inventory, registry, summaries, harness\n",
    "and judged each take their own options; -h after the word names them.\n",
);

const OPTIONS: [Opt; 14] = [
    Opt {
        names: &["-h", "--help"],
        kind: Kind::Help,
    },
    Opt {
        names: &["command"],
        kind: Kind::Positional,
    },
    value(&["--cfg"], true, cfg_choice),
    value(&["--module"], false, any),
    Opt {
        names: &["--crate"],
        kind: Kind::Repeated { check: any },
    },
    Opt {
        names: &["--target"],
        kind: Kind::Repeated { check: any },
    },
    value(&["--arch"], false, arch_choice),
    value(&["--list"], true, any),
    value(&["--ignored"], true, any),
    value(&["--output"], false, any),
    value(&["--outcomes"], false, any),
    Opt {
        names: &["--exit"],
        kind: Kind::Repeated {
            check: integer_check,
        },
    },
    Opt {
        names: &["--shares"],
        kind: Kind::Repeated {
            check: shares_check,
        },
    },
    value(&["--today"], false, any),
];

const fn value(names: &'static [&'static str], required: bool, check: crate::args::Check) -> Opt {
    Opt {
        names,
        kind: Kind::Value { required, check },
    }
}

fn choice(text: &Text, choices: &[&str]) -> Result<(), String> {
    if choices.iter().any(|choice| text.to_str() == Some(*choice)) {
        return Ok(());
    }
    let listed: Vec<String> = choices.iter().map(|choice| format!("'{choice}'")).collect();
    Err(format!(
        "invalid choice: {} (choose from {})",
        text.repr(),
        listed.join(", ")
    ))
}

fn cfg_choice(text: &Text) -> Result<(), String> {
    choice(text, &CFGS)
}

fn arch_choice(text: &Text) -> Result<(), String> {
    choice(text, &ARCHES)
}

/// `shares` reads `TARGET=N`: the name of a target that Cargo starts under a `Running` line, which a `doc:`
/// target lacks, and a count in ASCII digits of 2 to 256, the most shares that one byte can fill.
fn shares(text: &Text) -> Option<(String, usize)> {
    let (target, count) = text.to_str()?.rsplit_once('=')?;
    let digits = count.bytes().all(|byte| byte.is_ascii_digit());
    let count = count.parse().ok()?;
    let taken = !target.is_empty() && !target.starts_with(DOC_PREFIX);
    (taken && digits && (2..=256).contains(&count)).then(|| (target.to_owned(), count))
}

fn shares_check(text: &Text) -> Result<(), String> {
    let form = "TARGET=N, TARGET no doc: target and N from 2 to 256";
    let fault = || format!("invalid value: {} ({form})", text.repr());
    shares(text).map(drop).ok_or_else(fault)
}

/// `run` resolves default input paths relative to `top`.
pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let (stdout, stderr) = (io::stdout(), io::stderr());
    serve(
        top,
        args,
        &mut Unbuffered(stdout.as_fd()),
        &mut Unbuffered(stderr.as_fd()),
    )
}

pub fn serve(top: &Path, args: &[OsString], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let rest = args.get(1..).unwrap_or_default();
    match args.first().and_then(|word| word.to_str()) {
        Some("check") => super::check::command(top, rest, out, err),
        Some("samples") => super::samples::command(top, rest, out, err),
        Some("sections") => super::sections::command(rest, out, err),
        Some(word) if super::documents::WORDS.contains(&word) => {
            super::documents::command(top, word, rest, out, err)
        }
        _ => judged_command(top, args, out, err),
    }
}

pub(super) struct Args {
    pub command: Text,
    pub cfg: Text,
    pub module: Option<Text>,
    pub crates: Vec<Text>,
    pub targets: Vec<Text>,
    pub arch: Option<Text>,
    pub list: PathBuf,
    pub ignored: PathBuf,
    pub output: Option<PathBuf>,
    pub outcomes: Option<PathBuf>,
    pub exit: Option<Integer>,
    pub shares: Option<(String, usize)>,
    pub today: Text,
}

pub(super) fn parse_args(args: &[OsString]) -> Parsed<Args> {
    let reader = Reader::new(TOOL, USAGE, HELP, Prefixes::Select, &OPTIONS);
    let values = match reader.parse(args) {
        Parsed::Run(values) => values,
        Parsed::Help(help) => return Parsed::Help(help),
        Parsed::Refused { code, text } => return Parsed::Refused { code, text },
    };
    let text_of = |name: &str| values.get(name).map(Text::from_os);
    let path_of = |name: &str| values.get(name).map(PathBuf::from);
    let command = text_of("command").unwrap_or_default();
    if let Err(words) = choice(&command, &COMMANDS) {
        return reader.refuse(format!("argument command: {words}"));
    }
    let exit = values
        .get("--exit")
        .map(|exit| integer(&Text::from_os(exit)).expect("the reader checked the value"));
    let output = path_of("--output");
    if command == "run" && (output.is_none() || exit.is_none()) {
        return reader.refuse("run needs --output and --exit".to_owned());
    }
    let outcomes = path_of("--outcomes");
    let shares =
        text_of("--shares").map(|value| shares(&value).expect("the reader checked the value"));
    let ordinary = command == "run" && text_of("--cfg").unwrap_or_default() == "ordinary";
    for (option, given) in [
        ("--outcomes", outcomes.is_some()),
        ("--shares", shares.is_some()),
    ] {
        if given && !ordinary {
            return reader.refuse(format!("{option} needs run and --cfg ordinary"));
        }
    }
    if outcomes.is_some() && shares.is_some() {
        return reader.refuse("--shares takes no --outcomes".to_owned());
    }
    // The reader keeps the last value alone of an option, and a caller of several calls can give one of
    // these for each call.
    let repeated = |option: &&str| values.all(option).len() > 1;
    if shares.is_some() && ["--exit", "--shares"].iter().any(repeated) {
        return reader.refuse("--shares takes one --exit and no second --shares".to_owned());
    }
    let all = |name: &str| {
        values
            .all(name)
            .iter()
            .map(|value| Text::from_os(value))
            .collect()
    };
    Parsed::Run(Args {
        command,
        cfg: text_of("--cfg").unwrap_or_default(),
        module: text_of("--module"),
        crates: all("--crate"),
        targets: all("--target"),
        arch: text_of("--arch"),
        list: path_of("--list").unwrap_or_default(),
        ignored: path_of("--ignored").unwrap_or_default(),
        output,
        outcomes,
        exit,
        shares,
        today: text_of("--today").unwrap_or_else(local_day),
    })
}

pub(super) fn local_day() -> Text {
    // SAFETY: `time` with a null pointer reads the clock alone. `localtime_r` reads `now` and writes the
    // zeroed `tm`; both locals stay live through the call. `localtime_r` may read `TZ` from the
    // environment, so soundness rests on each writer of the environment keeping `set_var`'s contract.
    let tm = unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&now, &mut tm).is_null() {
            return Text::from(UNKNOWN_DAY);
        }
        tm
    };
    Text::from(format!(
        "{:04}-{:02}-{:02}",
        i64::from(tm.tm_year) + 1900,
        tm.tm_mon + 1,
        tm.tm_mday
    ))
}

/// `Judgment` holds what a judgment had set when it ended: the inventory's baseline once the inventory
/// loaded, the policy gaps once the registry judged the `--ignored` listing, the qualified rows' verdicts,
/// and the run's parsed summaries, each of which the report carries whatever refusal follows.
#[derive(Default)]
pub(super) struct Judgment {
    pub baseline: Option<Text>,
    pub gaps: Vec<Text>,
    pub rows: Vec<Value>,
    pub summaries: Option<Vec<(String, Summary)>>,
}

fn refused(code: i32, reason: Text) -> Reported {
    Reported::from(Error::Refused(super::Refusal::new(code, reason)))
}

fn member<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    match value {
        Value::Object(object) => object.get(key),
        _ => None,
    }
}

fn module_repr(module: Option<&Text>) -> String {
    module.map_or_else(|| "None".to_owned(), Text::repr)
}

fn fault(words: &str) -> Reported {
    Reported::from(Error::Fault(Text::from(words)))
}

/// `day_of` parses `--today` as `YYYY-MM-DD`. On failure it returns `Error::Fault` with a Python-style
/// `ValueError` message for malformed input, year 0, a month outside `1..=12`, or a day below 1 or past
/// the month's last.
pub(super) fn day_of(today: &Text) -> Result<Day, Error> {
    let invalid = || {
        Error::Fault(text!(
            "ValueError: Invalid isoformat string: ",
            today.repr()
        ))
    };
    let text = today.to_str().ok_or_else(invalid)?;
    if let Some(day) = Day::parse(text) {
        return Ok(day);
    }
    let bytes = text.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return Err(invalid());
    }
    let number = |digits: &[u8]| {
        digits.iter().try_fold(0u16, |sum, &digit| {
            digit
                .is_ascii_digit()
                .then(|| sum * 10 + u16::from(digit - b'0'))
        })
    };
    let (Some(year), Some(month), Some(_)) = (
        number(&bytes[0..4]),
        number(&bytes[5..7]),
        number(&bytes[8..10]),
    ) else {
        return Err(invalid());
    };
    let words = if year == 0 {
        "year 0 is out of range"
    } else if !(1..=12).contains(&month) {
        "month must be in 1..12"
    } else {
        "day is out of range for month"
    };
    Err(Error::Fault(text!("ValueError: ", words)))
}

/// `registry_cfgs` returns the registry cfgs whose rows declare the ignores of `cfg`, in the order the
/// registry's judge tries them for a test.
fn registry_cfgs(cfg: &str) -> Vec<&str> {
    match cfg {
        "miri" | "miri-sweep" => vec!["miri"],
        "qualified" | "qemu" => vec!["ordinary"],
        "asan" => vec!["ordinary", "asan"],
        other => vec![other],
    }
}

pub(super) fn load_declared(top: &Path) -> Result<(Value, Registry), Error> {
    load_documents(top, read_walked).map(|loaded| (loaded.declared, loaded.registry))
}

pub(super) fn load_documents(
    top: &Path,
    reader: fn(&Path, &Path) -> Result<Text, Error>,
) -> Result<Documents, Error> {
    load_with_catalog(top, &top.join(CATALOG), reader)
}

/// `load_with_catalog` gives `reader` the root `top` with each path it reads: the inventory and the
/// registry below `top`, and `catalog`, which an operand may place outside `top`.
pub(super) fn load_with_catalog(
    top: &Path,
    catalog: &Path,
    reader: fn(&Path, &Path) -> Result<Text, Error>,
) -> Result<Documents, Error> {
    declared_with_registry(
        &top.join(INVENTORY),
        &top.join(REGISTRY),
        catalog,
        &|path| reader(top, path),
    )
}

/// `judge` judges the listings that `args` names and, for `run`, the run, ending at the first refusal.
/// It loads the inventory and registry under `top` once, then reads `--list` and `--ignored` in order;
/// only `run` reads `--output`, after the listing checks succeed.
pub(super) fn judge(
    top: &Path,
    declared: Option<(&Value, &Registry)>,
    args: &Args,
    state: &mut Judgment,
    inputs: &Inputs<'_>,
) -> Result<Object, Reported> {
    let loaded;
    let (inventory, registry) = match declared {
        Some(pair) => pair,
        None => {
            loaded = load_declared(top)?;
            (&loaded.0, &loaded.1)
        }
    };
    let baseline = match member(inventory, "baseline") {
        Some(Value::String(baseline)) => baseline.clone(),
        _ => return Err(fault("the declared inventory holds no baseline")),
    };
    state.baseline = Some(baseline);
    let listing = {
        let text = inputs(&args.list)?;
        parse_listing(&text, "--list")?
    };
    let ignored = {
        let text = inputs(&args.ignored)?;
        parse_listing(&text, "--ignored")?
    };
    let cfg = args.cfg.to_str().unwrap_or_default();
    let module = args.module.as_ref();
    let has = |entry: &str, name: Option<&Text>| match (member(inventory, entry), name) {
        (Some(Value::Object(object)), Some(name)) => object.get_text(name),
        _ => None,
    };
    if cfg == "loom" && has("loom", module).is_none() {
        let shown = module_repr(module);
        let reason = text!(
            "the loom cfg needs --module; module ",
            shown,
            " is not in the inventory"
        );
        return Err(refused(TOOL_FAILURE, reason));
    }
    if cfg == "qualified"
        && member(has("qualified", module).unwrap_or(&Value::Null), "target").is_none()
    {
        let shown = module_repr(module);
        let reason = text!(
            "the qualified cfg needs --module naming a test lane; ",
            shown,
            " is not one"
        );
        return Err(refused(TOOL_FAILURE, reason));
    }
    let today = day_of(&args.today)?;
    state.gaps = judge_registry(registry, &registry_cfgs(cfg), module, &ignored, today)?;
    let (report, identities) = judge_listings(args, inventory, &listing, &ignored)?;
    if args.command != "run" {
        return Ok(report);
    }
    let exit = args.exit.as_ref().expect("a run has an exit");
    let output = inputs(args.output.as_deref().expect("a run has an output"));
    if cfg == "miri-sweep" {
        let seeds = match member(
            member(inventory, "miri_sweep").unwrap_or(&Value::Null),
            "seeds",
        ) {
            Some(Value::Integer(seeds)) => seeds.clone(),
            _ => return Err(fault("the miri_sweep entry holds no seed count")),
        };
        let output = output?;
        return judge_sweep(&output, &seeds, report, &identities, exit);
    }
    let output = output?;
    judge_output(
        top,
        args,
        state,
        inventory,
        &output,
        (report, &identities),
        inputs,
    )
}

fn judge_listings(
    args: &Args,
    inventory: &Value,
    listing: &Listing,
    ignored: &Listing,
) -> Result<(Object, Identities), Reported> {
    let module = args.module.clone().unwrap_or_default();
    match args.cfg.to_str().unwrap_or_default() {
        "loom" => judge_loom(inventory, &module, listing, ignored),
        "qemu" => judge_scoped(inventory, "qemu", listing, ignored),
        "qualified" => judge_qualified(inventory, &module, listing, ignored),
        "asan" => judge_asan(inventory, listing, ignored),
        cfg @ ("miri" | "miri-sweep") => {
            let entry = if cfg == "miri" { "miri" } else { "miri_sweep" };
            let selection = selection_tests(member(inventory, entry))?;
            judge_miri(inventory, listing, ignored, &selection)
        }
        _ => {
            let crates = if args.crates.is_empty() {
                match member(inventory, "ordinary") {
                    Some(Value::Object(ordinary)) => {
                        let mut names: Vec<Text> =
                            ordinary.iter().map(|(name, _)| name.clone()).collect();
                        names.sort();
                        names
                    }
                    _ => return Err(fault("the declared inventory holds no ordinary crates")),
                }
            } else {
                args.crates.clone()
            };
            let arch = args.arch.as_ref().and_then(Text::to_str);
            judge_ordinary(
                inventory,
                &crates,
                &args.targets,
                listing,
                ignored,
                None,
                arch,
            )
        }
    }
}

/// `own_harnesses` returns the targets of the inventory's `ordinary` crates that the crate's manifest
/// below `top` declares with `harness = false`.
fn own_harnesses(top: &Path, inventory: &Value) -> Result<Vec<Text>, Reported> {
    let Some(Value::Object(ordinary)) = member(inventory, "ordinary") else {
        return Err(fault("the declared inventory holds no ordinary crates"));
    };
    let mut own = Vec::new();
    for (krate, declared) in ordinary.iter() {
        let custom = custom_harnesses(top, krate)?;
        let targets = strings(member(declared, "targets"), "a crate's targets")?;
        let custom = |target: &&Text| runs_custom_harness(&custom, target);
        own.extend(targets.into_iter().filter(custom).cloned());
    }
    Ok(own)
}

fn judge_output(
    top: &Path,
    args: &Args,
    state: &mut Judgment,
    inventory: &Value,
    text: &Text,
    (mut report, identities): (Object, &Identities),
    inputs: &Inputs<'_>,
) -> Result<Object, Reported> {
    let cfg = args.cfg.to_str().unwrap_or_default();
    let module = args.module.clone().unwrap_or_default();
    let lane = || {
        member(inventory, "qualified")
            .and_then(|lanes| match lanes {
                Value::Object(lanes) => lanes.get_text(&module),
                _ => None,
            })
            .ok_or_else(|| fault("the declared inventory holds no such qualified lane"))
    };
    let mut parsed = match parse_summaries(text) {
        Ok(parsed) => parsed,
        Err(error) => {
            if let ("qualified", Error::Refused(refusal)) = (cfg, &error) {
                state.rows = unread_rows(lane()?, refusal.reason())?;
            }
            return Err(error.into());
        }
    };
    if let Some(directory) = &args.outcomes {
        let own = own_harnesses(top, inventory)?;
        let own = |target: &str| own.iter().any(|name| *name == target);
        for (target, unread) in recorded(text, &mut parsed, &own, directory, inputs)? {
            if let Some(Value::Object(counts)) = report.get_mut(&target) {
                counts.insert("unread_lines", count(unread));
            }
        }
    }
    state.summaries = Some(parsed.clone());
    let summaries = if cfg == "loom" {
        loom_summaries(&parsed, &module, &report)?
    } else if let Some((target, count)) = &args.shares {
        join_shares(&report, identities, parsed, (target, *count))?
    } else {
        parsed
    };
    if cfg == "qualified" {
        state.rows = judge_rows(top, lane()?, text, &summaries)?;
    }
    let exit = args.exit.as_ref().expect("a run has an exit");
    let unfiltered = matches!(cfg, "ordinary" | "asan");
    let report = judge_run(report, identities, &summaries, exit, unfiltered)?;
    if matches!(cfg, "miri" | "qualified" | "qemu") {
        check_scoped_filter(&report)?;
    }
    let blocked: Vec<Text> = state
        .rows
        .iter()
        .filter(|row| !matches!(member(row, "credited"), Some(Value::Bool(true))))
        .map(blocked_row)
        .collect();
    if !blocked.is_empty() {
        let reason = text!("blocked rows: ", Text::join(" | ", &blocked));
        return Err(Reported::refused(EXECUTION_MISMATCH, reason, &report));
    }
    Ok(report)
}

fn strings<'a>(value: Option<&'a Value>, what: &str) -> Result<Vec<&'a Text>, Reported> {
    let Some(Value::Array(items)) = value else {
        return Err(fault(&format!("{what} is no list")));
    };
    items
        .iter()
        .map(|item| match item {
            Value::String(text) => Ok(text),
            _ => Err(fault(&format!("an item of {what} is no string"))),
        })
        .collect()
}

fn selection_tests(entry: Option<&Value>) -> Result<Vec<Text>, Reported> {
    let tests = strings(
        entry.and_then(|entry| member(entry, "tests")),
        "a miri entry's tests",
    )?;
    Ok(tests.into_iter().cloned().collect())
}

/// `unread_rows` gives each row of `lane` the verdict of a run whose text the summaries' parse refused:
/// uncredited, with the refusal's sentence as its one reason.
fn unread_rows(lane: &Value, reason: &Text) -> Result<Vec<Value>, Reported> {
    let Some(Value::Array(rows)) = member(lane, "rows") else {
        return Err(fault("a qualified lane's rows are no list"));
    };
    rows.iter()
        .map(|row| {
            let mut verdict = Object::new();
            for key in ["id", "kind"] {
                let value =
                    member(row, key).ok_or_else(|| fault(&format!("a row has no {key}")))?;
                verdict.insert(key, value.clone());
            }
            verdict.insert("credited", Value::Bool(false));
            verdict.insert("reasons", Value::Array(vec![Value::String(reason.clone())]));
            Ok(Value::Object(verdict))
        })
        .collect()
}

fn blocked_row(row: &Value) -> Text {
    let id = match member(row, "id") {
        Some(Value::String(id)) => id.clone(),
        _ => Text::new(),
    };
    let reasons: Vec<Text> = match member(row, "reasons") {
        Some(Value::Array(reasons)) => reasons
            .iter()
            .filter_map(|reason| match reason {
                Value::String(reason) => Some(reason.clone()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    text!(id, ": ", Text::join("; ", &reasons))
}

fn verdict_of(code: i32) -> &'static str {
    match code {
        CREDITED => "credited",
        INVENTORY_MISMATCH => "inventory mismatch",
        ZERO_SELECTION => "zero selection",
        EXECUTION_MISMATCH => "execution mismatch",
        _ => "tool failure",
    }
}

/// `document` is the report of a judgment that ended with `code`, whose `targets` the caller gives.
pub(super) fn document(
    args: &Args,
    state: &Judgment,
    code: i32,
    reason: Option<&Text>,
    targets: Object,
) -> Value {
    let mut document = Object::new();
    document.insert("cfg", Value::String(args.cfg.clone()));
    let baseline = state.baseline.clone().map_or(Value::Null, Value::String);
    document.insert("baseline", baseline);
    let number = Integer::from(u64::try_from(code).unwrap_or_default());
    document.insert("code", Value::Integer(number));
    document.insert("verdict", Value::String(Text::from(verdict_of(code))));
    document.insert("credited", Value::Bool(code == CREDITED));
    document.insert("reason", reason.cloned().map_or(Value::Null, Value::String));
    document.insert("targets", Value::Object(targets));
    let gaps = state.gaps.iter().cloned().map(Value::String).collect();
    document.insert("policy_gaps", Value::Array(gaps));
    document.insert(
        "module",
        args.module.clone().map_or(Value::Null, Value::String),
    );
    document.insert("rows", Value::Array(state.rows.clone()));
    Value::Object(document)
}

/// `verdict` judges `args` and returns its report with the state the judgment ended in. The report's
/// `targets` is the judge's report on a credit, the one its refusal carried on a refusal, and empty on a
/// fault.
pub(super) fn verdict(top: &Path, args: &Args, inputs: &Inputs<'_>) -> (Value, Judgment) {
    verdict_of_declared(top, None, args, inputs)
}

pub(super) fn verdict_of_declared(
    top: &Path,
    declared: Option<(&Value, &Registry)>,
    args: &Args,
    inputs: &Inputs<'_>,
) -> (Value, Judgment) {
    let mut state = Judgment::default();
    let (code, reason, targets) = match judge(top, declared, args, &mut state, inputs) {
        Ok(report) => (CREDITED, None, report),
        Err(Reported {
            error: Error::Refused(refusal),
            report,
        }) => (refusal.code(), Some(refusal.reason().clone()), report),
        Err(Reported {
            error: Error::Fault(words),
            ..
        }) => (
            TOOL_FAILURE,
            Some(text!("unexpected ", words)),
            Object::new(),
        ),
    };
    let report = document(args, &state, code, reason.as_ref(), targets);
    (report, state)
}

pub(super) fn written(out: &mut dyn Write, text: &str) -> io::Result<()> {
    out.write_all(text.as_bytes())?;
    out.flush()
}

/// `refusal_line` writes `select-tests: <words>` on `err` and returns 2, or 120 where the write fails.
pub(super) fn refusal_line(err: &mut dyn Write, words: &Text) -> u8 {
    written(err, &format!("{TOOL}: {words}\n")).map_or(STREAM_FAILED, |()| 2)
}

pub(super) fn stopped(err: &mut dyn Write, error: &Error) -> u8 {
    match error {
        Error::Refused(refusal) => refusal_line(err, refusal.reason()),
        Error::Fault(words) => refusal_line(err, &text!("unexpected ", words)),
    }
}

pub(super) fn answered<T>(
    parsed: Parsed<T>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<T, u8> {
    match parsed {
        Parsed::Run(values) => Ok(values),
        Parsed::Help(help) => Err(written(out, &help).map_or(STREAM_FAILED, |()| 0)),
        Parsed::Refused { code, text } => Err(written(err, &text).map_or(STREAM_FAILED, |()| code)),
    }
}

fn judged_command(top: &Path, args: &[OsString], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let args = match answered(parse_args(args), out, err) {
        Ok(args) => args,
        Err(exit) => return exit,
    };
    let (report, state) = verdict(top, &args, &|path| read(path).map(Cow::Owned));
    let line = format!("{}\n", json::line_sorted(&report));
    if written(out, &line).is_err() {
        return STREAM_FAILED;
    }
    let mut said = String::new();
    if let Some(Value::String(reason)) = member(&report, "reason") {
        said.push_str(&format!("{TOOL}: {reason}\n"));
    }
    for gap in &state.gaps {
        said.push_str(&format!("{TOOL}: policy gap: {gap}\n"));
    }
    if !said.is_empty() && written(err, &said).is_err() {
        return STREAM_FAILED;
    }
    match member(&report, "code") {
        Some(Value::Integer(code)) => code.to_string().parse().unwrap_or(2),
        _ => 2,
    }
}

/// `summary_value` is `summary` as the summaries' document writes it, its members in the parse's order.
pub(super) fn summary_value(summary: &Summary) -> Value {
    let names = |names: &[String]| {
        Value::Array(
            names
                .iter()
                .map(|name| Value::String(Text::from(name.as_str())))
                .collect(),
        )
    };
    let mut object = Object::new();
    object.insert("lines", Value::Integer(summary.lines().into()));
    object.insert("passed", Value::Integer(summary.passed().clone()));
    object.insert("failed", Value::Integer(summary.failed().clone()));
    object.insert("ignored", Value::Integer(summary.ignored().clone()));
    object.insert("filtered", Value::Integer(summary.filtered().clone()));
    object.insert("ok", names(summary.ok()));
    object.insert("FAILED", names(summary.failed_names()));
    object.insert("ignored_names", names(summary.ignored_names()));
    Value::Object(object)
}

pub(super) fn summaries_value(summaries: &[(String, Summary)]) -> Value {
    let mut object = Object::new();
    for (target, summary) in summaries {
        object.insert(target.as_str(), summary_value(summary));
    }
    Value::Object(object)
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
