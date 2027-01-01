//! Ambiguous options take precedence over the command word, which takes precedence over later help.

use std::ffi::{OsStr, OsString};

use super::policy::EVENT_HEAVY;

#[cfg(target_os = "linux")]
use super::report::Output;
use super::report::TOOL;
use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, Reads, Values, any};
use crate::text::Text;

const USAGE: &str = "usage: verify-receipts [options] {admit,receipt,credit,aggregate,gate,row}";
const HELP: &str = "usage: verify-receipts [options] {admit,receipt,credit,aggregate,gate,row}\n\n\
    Admit obligation records and credit them from lane receipts.\n\n\
    options: --lanes --event --action --run --run-attempt --job --module --evidence --revision\n\
    --receipt --read-only --base --ledger --project --row --record --package --target --test\n\
    --mutant\n\n\
    admit --ledger PATH, once for each ledger, reads the ledger at PATH, a path below the\n\
    checkout's top, and refuses an entry whose link to a record of verification/obligations.json\n\
    does not resolve. A verification ledger holds rows, each with the judge that names its record;\n\
    a formal ledger holds targets and properties, a property naming its record in intent.ref. A\n\
    file of another form is refused by name. A ledger is a JSON file. A row holds id, status\n\
    (open or credited), judge, statement.path and mutant.path, each a path below the top, and\n\
    the texts mutant.old, mutant.new and mutant.expect, each one line, and an assumption of a\n\
    row or a property's intent.ref names a record by the words verification/obligations.json,\n\
    record ID and nothing ahead of them. admit refuses a row that lacks one of those five\n\
    members, or whose mutant.old or mutant.new holds a line feed, by the reading that row\n\
    makes of them, and prints a line ledger-word on standard error, with no refusal, for an\n\
    assumption or an intent.ref that is a record's id in one word and so names no record.\n\
    With no --ledger, admit reads each ledger that a line\n\
    of verification/ledgers.txt names, and no ledger where that file is absent or empty. With\n\
    --base REF, admit also holds each ledger it reads and, with no --ledger, the list to the merge\n\
    base of REF and HEAD, and refuses a row that the base holds and that now reads neither\n\
    open nor credited.\n\n\
    row --ledger PATH [--project PATH] --row ID --job LANE, with --module MODULE behind the job\n\
    for the jobs loom, genmc, kani and tlc alone, and with --record ID, or with --package\n\
    NAME --target TARGET and --test ID once or more, judges one row of a verification ledger\n\
    through its lane's own judge. The row's judge is scripts/tool.sh verify-receipts row and\n\
    these words in this order; row takes them in any order, each but --test once, and refuses\n\
    words that name another judge than the row's. It reads the ledger, the project file and the\n\
    row's files as HEAD holds them, and the lane run whose evidence directory EVIDENCE names,\n\
    with the receipt the lane's receipt step saved there; with no EVIDENCE it runs the lane's\n\
    own recipe in a clean scratch copy of HEAD, under the toolchains and the versions of the\n\
    native install that HEAD's workflow states. A stored run of the workspace lane is made\n\
    outside the workflow at the commit that row judges, in a clean checkout, by the commands\n\
    of the workflow's workspace job under one EVIDENCE and the workflow's env values, with\n\
    SPDK_PKG_CONFIG_PATH naming the host's own install: bash scripts/rust-lane.sh toolchains\n\
    where the host lacks a pinned toolchain, then bash scripts/rust-lane.sh workspace, with\n\
    CARGO_BUILD_JOBS=2, then bash scripts/rust-lane.sh summary workspace, then bash\n\
    scripts/tool.sh verify-receipts credit --job workspace --evidence with that directory,\n\
    which saves the receipt there. Make no edit, commit or checkout between\n\
    the lane's start and the credit step: the lane records its commit in commit.txt of the\n\
    evidence, and row refuses a run with no such record. Each workspace row of a ledger is\n\
    then judged with EVIDENCE naming that directory, so those rows cost one lane run. An\n\
    EVIDENCE at which no directory stands, or whose directory holds no receipt.json, is exit\n\
    2 ahead of the admission. A run from a clean tree whose lane left no report.json says\n\
    beside its refusal how the lane's first step ended its error stream.\n\
    HEAD holds the root manifest, the lock file,\n\
    the census's declaration and the lane's declared inputs as regular files, and for a row\n\
    of every lane each file of the declaration that the admission reads for a checker job that\n\
    a record of its catalog names or that its workflow credits by profiles. The admission\n\
    reads a package's sources in the checkout, so an entry that Git does not track, an\n\
    ignored one among them, under crates/NAME/src, or at that path's own name or a name above\n\
    it, is exit 2. So is a link of HEAD whose target is absolute, passes above the top or\n\
    names no regular file or directory of HEAD. An exact test is held to an ok outcome in the\n\
    lane's receipt and under the judge's own target in the lane's run, the library's for lib; a\n\
    target that HEAD's package does not hold, or whose test executable's name a second tested\n\
    target of the package bears, or a tested target of another package of HEAD's workspace, or\n\
    that scripts/test-inventory.json does not list for the package, or lists for another as\n\
    well, is exit 2. A run of exact tests, stored or live, reads HEAD's targets from Cargo in a\n\
    scratch copy, so it needs a TMPDIR that the caller alone controls and cargo on the search\n\
    path. The mutant run takes a test by its package and target, the library as lib or an\n\
    integration test of the package, and no other kind of target. It reruns a record's test in\n\
    the one tested target of its package whose test executable bears the name that\n\
    scripts/test-inventory.json lists the test under, read from Cargo as well: a name that no\n\
    tested target of the package bears, or more than one, is exit 2.\n\
    A module keys the records and the receipts of the jobs loom, genmc, kani and tlc, and the\n\
    judge of a row of one names it: a keyed job with no module or an empty one, another job\n\
    with a module, and --module given twice are exit 2 ahead of the receipt's placement, of the\n\
    ledger's read and of any lane's judgment, so an earlier receipt at the path --receipt names\n\
    stays. A module other than the row's own\n\
    names another judge than the row's: the ledger's read refuses it behind the placement of\n\
    the receipt, so it clears an earlier receipt there, where the module is a word the command\n\
    takes; one that names an absolute path or is no such word is exit 2 ahead of the\n\
    placement, so the receipt stays. row hands the module to the read-only\n\
    path of credit, which decides whether the job and the module cover the record. An arm of\n\
    row serves each of the jobs loom, kani and tlc and none serves genmc, so a row of that one\n\
    ends at exit 2, and admit reads no link of a row's judge to a record of it; it\n\
    does resolve such a record where the row's assumptions name it. The word amends the\n\
    verification contract's specification, whose clause\n\
    has a judge string keep its form: the judge of a keyed job names its module in that one\n\
    word, and the judge of any other job names none.\n\
    --receipt FILE names the row's receipt, outside the tree and in a directory that the caller\n\
    alone controls: a receipt in or below a directory that another user owns or can write, a\n\
    plain /tmp among them, is exit 2, and so is a receipt whose directory, at the run's end,\n\
    no longer stands where the run checked it. --mutant applies the row's one-line mutant in\n\
    a scratch copy, where an item of frozen_paths of the project file covers its target, and\n\
    reruns the selection's tests through reproduce-test, under the stable toolchain that\n\
    HEAD's workflow states and, for a rerun of the workspace or the long-run lane, the\n\
    workspace lane's dev profile. The toolchain is set as\n\
    RUSTUP_TOOLCHAIN, which binds a cargo that rustup starts: for a caller whose cargo on the\n\
    search path is no rustup proxy, the rerun builds with that Cargo, whatever the workflow\n\
    pins, and a run of exact tests reads HEAD's targets with it. The lane's steps, the\n\
    reading of HEAD's targets and a rerun inherit no CARGO_PROFILE_* variable of the\n\
    caller's: the lane's script exports its own values, and the other two hold the lane's\n\
    three values of the dev profile alone. A profile that a Cargo configuration file states,\n\
    the compiler's flags and a compiler wrapper stay the caller's. The reading and a rerun\n\
    run under a home directory of their own beside their scratch copy, which goes with the\n\
    copy, and read the caller's rustup and Cargo homes: RUSTUP_HOME and CARGO_HOME as the\n\
    caller names them, and for one that the caller does not name .rustup or .cargo below the\n\
    caller's HOME. A test that writes below its HOME so leaves the caller's home as it stood;\n\
    a test's other writes are not bounded. A rerun of the workspace lane builds its target\n\
    over the workspace's\n\
    packages, as the lane's cargo test --locked --workspace does, so with the features that the\n\
    workspace's members ask of each package, and runs the test executable of the test's own\n\
    package and target; a build that names no one such executable is exit 2. Ahead of the\n\
    reruns of the workspace lane of a selection that holds a library's test, row builds the\n\
    workspace's library tests\n\
    by the lane's two selections, the arrays library and tools_library of HEAD's\n\
    scripts/rust-lane.sh, so that the kernel library's test compiler and the tools library's\n\
    never run in one build; a script that states no such array, and a build that fails, are\n\
    exit 2. A rerun holds\n\
    KESTRIKE_REQUIRE_BODY=1, under which a case whose body cannot run on the host fails, so such a\n\
    case gives no verdict. Exit 0 is credited, or a surviving mutant, 1 a mismatch, or a mutant\n\
    the row's own check rejected, 3 an incomplete run and 2 a tool failure. A rejected mutant's\n\
    detail, which its receipt's key holds, is the failed test's id, FAILED: and the row's expected\n\
    text; the line of that test's output that holds the text stands in the report as said and on\n\
    standard error, and in no receipt.\n\
    Under --mutant a request that row refuses (a target no frozen path covers, an old text that\n\
    does not stand once, a selection the reproducer cannot rerun) is exit 2 ahead of the live\n\
    judgment, also where the lane run is incomplete, and the first two of them ahead of the\n\
    admission. A run that row refuses behind its reading of\n\
    the receipt's place leaves no file there, and a place that row refuses is left as it stood.\n\
    Words that the tool's reader refuses ahead of row (an option of another command, an unknown\n\
    option, an ambiguous prefix, --module or another option with no operand) and words that row\n\
    refuses itself, ahead of its reading of the place, touch no file, so a receipt of an earlier\n\
    run stays. A run\n\
    removes its scratch copies; one that the system kills leaves verify-receipts-row-* under\n\
    TMPDIR. Every run records a signal that reaches the command from its read of HEAD's commit\n\
    on, ahead of every read of the checkout's files: a run that a signal interrupts there is\n\
    exit 3, but for a signal that ends a Git child of an opening read or of a scratch copy, or\n\
    that the admission's census takes, which is exit 2; where its closing comparison of the\n\
    checkout then fails, as under a signal that also ends that comparison's Git, it is exit 3\n\
    still and leaves no receipt. Ahead of that point a signal ends the command as it ends any\n\
    process. Every run stages files of its own under TMPDIR,\n\
    or /tmp where it names none: a TMPDIR inside the tree, its Git directories or the evidence, or\n\
    one at or under a directory that a user other than the caller and root owns, or that its group\n\
    or others can write with no sticky bit, is exit 2.\n\
    A stored run of the workspace, the long-run, the loom or the tlc lane is judged where its\n\
    evidence holds commit.txt, which the lane writes ahead of its main build, with HEAD's commit\n\
    and one line feed: evidence with no such record, or with another commit, is exit 2, and so is\n\
    a lane receipt that binds another digest of the record than row's own read gives, or none.\n\
    The rc11, genmc, verus, kani, tlc and quint lanes record their own end behind their judge.\n\
    credit, aggregate and row take a credited receipt of one only beside an exit.txt of 0 and\n\
    one line feed and no failure.txt, but for a Quint join, which also passes with neither\n\
    file where no shard's directory holds one; another end, or none, is tool-failure, exit 2\n\
    in row, and so is a failure.txt beside a receipt of a tag comparison lane. No digest of\n\
    the receipt binds the two files.\n\
    For the quint lane row judges a record on a stored lane run alone: with no EVIDENCE it is\n\
    exit 2, and exact tests are exit 2. A run of one job is judged in the evidence directory\n\
    its runner wrote, and a join of shards in the join's evidence directory, which holds each\n\
    shard's own artifact in a directory under shards, as the lane's evidence artifact does,\n\
    as the run its shards name: the caller's\n\
    environment holds GITHUB_RUN_ID and GITHUB_RUN_ATTEMPT, or QUINT_HOST_RUN with neither of\n\
    them, as the lane's join held them, and with another run or none it is exit 2. row takes\n\
    no run from the saved receipt: with another run or none, a live and a mutant judgment\n\
    alike write no receipt and credit nothing. To judge a stored join away from the run that\n\
    made it, set those variables to the producing run's values, which the saved receipt\n\
    states in its ci, or in its host for a host run, and unset the others. A stored run with\n\
    no results.json, or with a shard that holds none, states no revision and is exit 2, and\n\
    one whose results state another revision than HEAD is exit 2 whatever the run's exit.\n\
    So is a join with a shard whose results state another run or attempt than the join's.\n\
    There --mutant reruns nothing. Of the record's controls it takes the one whose case\n\
    declares the mutant's old and new text as its one replacement in the file at the mutant's\n\
    path; no such control, or two, is exit 2. Exit 1 names that control with its declared\n\
    outcome, where the row's expected text ends that line and holds the outcome whole; with\n\
    another expected text it is exit 2.\n\
    For the long-run lane row judges a record of the lane, and exact tests are exit 2. With no\n\
    EVIDENCE row runs the long-run job's two steps, the lane's and its summary's, in a clean\n\
    copy and under a home of its own: the lane installs the pinned Quint tools there anew, so\n\
    the run needs the network, also for a record whose cases start no Quint. The steps are\n\
    this tool's own, whatever HEAD's workflow states, and its pins and its counts of Cargo's\n\
    jobs and of test threads are HEAD's, with SPDK_PKG_CONFIG_PATH as the caller names it. An\n\
    inventory that declares no such lane is exit 2. --mutant reruns the record's tests in\n\
    order, and an entry of its controls adds none, through reproduce-test, in the one target\n\
    that HEAD's inventory names for the lane, built by its package alone, with a watchdog of\n\
    1800 seconds a test. It stops at the first one that fails with the row's expected text,\n\
    so a rejection says nothing of the tests behind that one; the first line of the failed\n\
    test's output that holds the text has to be one that the report can carry. A rerun judges\n\
    no witness line, so a mutant that changes such a line alone survives. --mutant is exit 2\n\
    for the record grace-other-seed-traces-replay, for a record that lists the test\n\
    grace::traces_of_sixteen_other_seeds_replay_against_the_grace_words, in whatever package\n\
    and target, which starts tools that the lane puts in place, and for a lane whose target\n\
    is an integration test named lib.\n\
    For the kani lane row judges a record of the judge's own profile; exact tests, a record of\n\
    another profile and a record of another job are exit 2. A stored run holds commit.txt as\n\
    the others do. Its receipt binds kani-run.json in that file's place, whose commit and clean\n\
    tree the lane's judge holds to HEAD. With no EVIDENCE row runs the kani job's profile step\n\
    and its summary in a clean copy, under HEAD's STABLE, NIGHTLY, KANI and CARGO_BUILD_JOBS\n\
    and the caller's home, below which the lane installs Kani and takes an installation that\n\
    stands there as it stands. A run that was stopped is exit 3, one that the judge refused by a\n\
    mismatch of a harness that the record names is exit 1, and every other refusal is exit 2:\n\
    the receipt of a refused run lists no harness, and the judge gives the first refusal it\n\
    meets. --mutant asks for a credited run first. It installs Kani by the lane's own step in a\n\
    copy of HEAD, applies the row's line there and runs each harness that the record names, its\n\
    tests and then its controls', by itself, in the words of a batch of the lane at two workers\n\
    and within 72 minutes. A harness rejects the mutant where its run went to its end and failed\n\
    a check whose description is the row's expected text, one line, byte for byte: exit 1, also\n\
    behind a harness that failed otherwise. A harness that was stopped is exit 3. Where each\n\
    harness verifies the mutant survived, and every other end is exit 2, a build that fails and\n\
    a harness that fails another check alone among them. A stored run that lies inside a\n\
    directory where that step installs, or that holds one, is exit 2.\n\
    For the loom lane row judges a record of the judge's module, or exact tests of the\n\
    library that holds the module, named as --package and --target lib. A credited or a\n\
    mismatched detail states what the run shows of Loom's search, ahead of the records the row\n\
    assumes: the version of Loom from the lane's pins, and that loom-env.txt of the evidence\n\
    records no LOOM_ variable in the lane's environment. A run from a clean tree reads the\n\
    env table of the Cargo configuration in effect for its copy ahead of the lane and behind\n\
    its steps; a LOOM_ entry at either reading is exit 2, and its detail states both readings.\n\
    A stored run's detail says that Cargo's env table is unread, and neither detail claims\n\
    the bounds a model ran under. For a credit or a mismatch, evidence with no loom-env.txt\n\
    or with a variable recorded there, a lane receipt that binds no digest of that file or\n\
    another digest than its bytes give, and a receipt whose pins name no one version of\n\
    Loom, are exit 2; a run that was stopped ahead of its verdict is exit 3. --mutant reruns\n\
    each test of the selection through reproduce-test --release under --cfg loom and no\n\
    LOOM_ variable, with a watchdog of 3600 seconds a test.\n\
    For the tlc lane row judges a record of the judge's own profile; exact tests, a record of\n\
    another profile and a record of another job are exit 2. EVIDENCE names the lane's evidence\n\
    directory or an intact copy of it, with the receipt the lane's judge saved there. A run\n\
    that the lane's judge refused as a whole attributes no case: one whose receipt records an\n\
    interrupted model check, exit 124 of the lane's limit, 130 or 143, is exit 3, and every\n\
    other is exit 2 with the lane's reason, under --mutant as\n\
    well. An entry directly under tla/ whose name ends in .tla or .cfg and that is no\n\
    regular file of the checkout and of HEAD is exit 2, ahead of the lane and at the run's\n\
    close. With no EVIDENCE row runs the hosted tlc job's two steps in a clean copy under\n\
    TMPDIR, with the caller's HOME, where the lane keeps the pinned JDK and TLA+ tools jar\n\
    and compares both with the digests of verification/tlc/expected.json ahead of its first\n\
    start of either; a cold cache, or a cached tool that differs, needs\n\
    GH_TOKEN, and the run takes the lane's whole time. A case's entry in a detail is its name\n\
    with ok for a check that completes, and otherwise with the outcome line its case declares.\n\
    There --mutant reruns nothing. Of the record's controls it takes the one whose case\n\
    declares the mutant's old and new text as its mutation of the model at the mutant's path,\n\
    read less one final line feed where both texts end in one; no such control, or two, is\n\
    exit 2, and so is a control whose declared outcome is no violation of an invariant or of\n\
    an action property. Exit 1 names that control with its declared outcome, where the row's\n\
    expected text ends that line and holds the outcome whole; with another expected text it\n\
    is exit 2.\n";

pub(super) const COMMANDS: [&str; 6] = ["admit", "receipt", "credit", "aggregate", "gate", "row"];

/// The keyed jobs: a module keys the records and the receipts of each, so `receipt`, `credit`
/// and `admit` need `--module` for one, and the judge of a row of one names its module.
pub(super) const KEYED: [&str; 4] = ["loom", "genmc", "kani", "tlc"];

/// The options `row` shares with another command. The reader keeps each value of an option
/// that `row` takes once, so that `row` refuses a second value where another command takes the
/// last.
const SHARED: [&str; 4] = ["--ledger", "--job", "--module", "--receipt"];
/// The options of `row` alone. `row` takes each but `--test` once, which it holds its words to.
const ROW: [&str; 7] = [
    "--project",
    "--row",
    "--record",
    "--package",
    "--target",
    "--test",
    "--mutant",
];

const fn value(names: &'static [&'static str]) -> Opt {
    Opt {
        names,
        kind: Kind::Value {
            required: false,
            check: any,
        },
    }
}

const fn repeated(names: &'static [&'static str]) -> Opt {
    Opt {
        names,
        kind: Kind::Repeated { check: any },
    }
}

const OPTIONS: &[Opt] = &[
    Opt {
        names: &["-h", "--help"],
        kind: Kind::Help,
    },
    Opt {
        names: &["command"],
        kind: Kind::Positional,
    },
    value(&["--lanes"]),
    value(&["--event"]),
    value(&["--action"]),
    value(&["--run"]),
    value(&["--run-attempt"]),
    repeated(&["--job"]),
    repeated(&["--module"]),
    value(&["--evidence"]),
    value(&["--revision"]),
    repeated(&["--receipt"]),
    Opt {
        names: &["--read-only"],
        kind: Kind::Flag,
    },
    value(&["--base"]),
    repeated(&["--ledger"]),
    repeated(&["--project"]),
    repeated(&["--row"]),
    repeated(&["--record"]),
    repeated(&["--package"]),
    repeated(&["--target"]),
    repeated(&["--test"]),
    Opt {
        names: &["--mutant"],
        kind: Kind::Flag,
    },
];

/// `refused` returns the reader's diagnostic for `message` with exit code 2.
#[cfg(target_os = "linux")]
pub(super) fn refused(message: String) -> Output {
    let reader = Reader::new(TOOL, USAGE, HELP, Prefixes::Select, OPTIONS);
    match reader.refuse::<Values>(message) {
        Parsed::Refused { code, text } => Output::diagnostic(code, text),
        _ => Output::diagnostic(2, String::new()),
    }
}

/// `taken_as_values` tells whether the command's reader takes each of `words` as a value: not as
/// an option of its table, an unknown option, a prefix of several options or the `--` that ends
/// the options. Its one caller, the pointer rule's reading of a judge, is compiled on Linux alone.
#[cfg(target_os = "linux")]
pub(super) fn taken_as_values(words: &[&str]) -> bool {
    let reader = Reader::new(TOOL, USAGE, HELP, Prefixes::Select, OPTIONS);
    let value = |word: &&str| matches!(reader.reads(OsStr::new(word)), Ok(Reads::Value));
    words.iter().all(value)
}

/// Finding the command before a later refusal can take one parse per argument.
/// Classifying each growing prefix costs quadratic work in the supplied argument count.
pub(super) fn parse(args: &[OsString]) -> Parsed<Values> {
    let reader = Reader::new(TOOL, USAGE, HELP, Prefixes::Select, OPTIONS);
    for arg in args {
        match reader.reads(arg) {
            Ok(Reads::End) => break,
            Err(reason) => return reader.refuse(reason),
            Ok(_) => (),
        }
    }
    for end in 1..=args.len() {
        match reader.parse_known(&args[..end]) {
            Parsed::Help(_) => break,
            Parsed::Refused { .. } => continue,
            Parsed::Run((values, _)) => {
                let word = values
                    .get("command")
                    .expect("command is a required positional");
                if !COMMANDS.iter().any(|command| word == *command) {
                    return reader.refuse(format!(
                        "argument command: invalid choice: {} (choose from 'admit', 'receipt', 'credit', 'aggregate', 'gate', 'row')",
                        Text::from_os(word).repr()
                    ));
                }
                break;
            }
        }
    }
    match reader.parse(args) {
        Parsed::Run(values) => match checked(&values) {
            Some(reason) => reader.refuse(reason),
            None => Parsed::Run(values),
        },
        parsed => parsed,
    }
}

fn present(values: &Values, name: &str) -> bool {
    values.get(name).is_some_and(|value| !value.is_empty())
}

/// `checked` returns the first argument error in this order: `--base` on a command other than
/// `admit`; for `row`, an option outside [`SHARED`] and [`ROW`], its other needs being the
/// judge's, which the command holds to the row's own; `--ledger` on a command other than
/// `admit`, then an option of `row` alone; for `aggregate`, missing `--lanes` or an
/// unrecognized or missing `--event`, then a missing or empty `--revision`, `--run`, or
/// `--run-attempt`; for `receipt` and `credit`, missing `--job` or `--evidence`; then, for
/// `admit` as well, missing `--module` for a job of [`KEYED`].
fn checked(values: &Values) -> Option<String> {
    let command = values.get("command")?;
    if values.get("--base").is_some() && command != "admit" {
        return Some("--base names the commit admit compares the catalog with".into());
    }
    let given = |name: &&&str| !values.all(name).is_empty();
    if command == "row" {
        let own = |name: &&&str| SHARED.contains(name) || ROW.contains(name);
        let names = OPTIONS.iter().flat_map(|option| option.names);
        let mut foreign = names.filter(|name| **name != "command" && !own(name));
        let name = foreign.find(given)?;
        let named = match *name {
            "--evidence" => "; the variable EVIDENCE names a stored lane run",
            _ => "",
        };
        return Some(format!("{name} is no option of row{named}"));
    }
    if values.get("--ledger").is_some() && command != "admit" {
        return Some("--ledger names a ledger admit reads".into());
    }
    if let Some(name) = ROW.iter().find(given) {
        return Some(format!("{name} is an option of row alone"));
    }
    if command == "gate" {
        return None;
    }
    if command == "aggregate" {
        let event = values.get("--event");
        let known = EVENT_HEAVY
            .iter()
            .any(|(name, _)| event == Some(OsStr::new(name)));
        if values.get("--lanes").is_none() || !known {
            return Some(
                "aggregate needs --lanes and --event, one of ['pull_request', 'push', 'schedule', 'workflow_dispatch']"
                    .into(),
            );
        }
        if !(present(values, "--revision")
            && present(values, "--run")
            && present(values, "--run-attempt"))
        {
            return Some("aggregate needs the expected --revision, --run and --run-attempt".into());
        }
        return None;
    }
    let admit = command == "admit";
    let command = Text::from_os(command);
    if !admit && (values.get("--job").is_none() || values.get("--evidence").is_none()) {
        return Some(format!("{command} needs --job and --evidence"));
    }
    let job = values.get("--job").map(Text::from_os)?;
    let modular = KEYED.iter().any(|name| job == *name);
    (modular && values.get("--module").is_none()).then(|| format!("the {job} job needs --module"))
}
