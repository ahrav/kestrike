//! Each replay case specifies one invocation of the peak runner: its words, its standard input, the
//! entries its directory holds at the start and its environment. `{dir}` in a word, a value or a
//! link target stands for the case's directory.

pub(super) const DIR: &str = "{dir}";

const LIBRARY: u64 = 4096;
const COMPILER: u64 = 11264;
const PATTERNS: [&str; 3] = [
    "kestrike-[0-9a-f]+",
    "net_unit-[0-9a-f]+",
    "failover_unit-[0-9a-f]+",
];

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Entry {
    Dir(String),
    File(String, u32, Vec<u8>),
    Link(String, String),
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Case {
    pub name: String,
    pub source: &'static str,
    pub words: Vec<String>,
    pub stdin: Vec<u8>,
    pub setup: Vec<Entry>,
    pub env: Vec<(String, String)>,
    /// Files whose rows hold a measured peak, which both runs replace by `{peak}`.
    pub peaks: Vec<String>,
    pub landlock: bool,
    pub differences: Vec<&'static str>,
}

pub(super) struct Difference {
    pub id: &'static str,
    pub why: &'static str,
    pub stream: &'static str,
    pub script: &'static str,
    pub tool: &'static str,
}

impl Case {
    fn new(name: impl Into<String>, source: &'static str, words: &[&str]) -> Self {
        let at = |path: &str| format!("{DIR}/{path}");
        Self {
            name: name.into(),
            source,
            words: words.iter().map(|word| (*word).to_owned()).collect(),
            stdin: Vec::new(),
            setup: ["home", "tmp", "evidence"]
                .map(|path| Entry::Dir(path.to_owned()))
                .to_vec(),
            env: vec![
                ("HOME".into(), at("home")),
                ("TMPDIR".into(), at("tmp")),
                ("LC_ALL".into(), "C.UTF-8".into()),
            ],
            peaks: Vec::new(),
            landlock: false,
            differences: Vec::new(),
        }
    }

    fn file(mut self, path: &str, bytes: &[u8]) -> Self {
        self.setup
            .push(Entry::File(path.into(), 0o644, bytes.to_vec()));
        self
    }

    fn program(mut self, path: &str, text: &str) -> Self {
        self.setup
            .push(Entry::File(path.into(), 0o755, text.as_bytes().to_vec()));
        self
    }

    fn dir(mut self, path: &str) -> Self {
        self.setup.push(Entry::Dir(path.into()));
        self
    }

    fn link(mut self, path: &str, target: &str) -> Self {
        self.setup.push(Entry::Link(path.into(), target.into()));
        self
    }

    fn env(mut self, name: &str, value: &str) -> Self {
        self.env.retain(|(held, _)| held != name);
        self.env.push((name.into(), value.into()));
        self
    }

    fn unset(mut self, name: &str) -> Self {
        self.env.retain(|(held, _)| held != name);
        self
    }

    fn stdin(mut self, bytes: &[u8]) -> Self {
        self.stdin = bytes.to_vec();
        self
    }

    fn peaks(mut self, path: &str) -> Self {
        self.peaks.push(path.into());
        self
    }

    fn held(mut self) -> Self {
        self.landlock = true;
        self
    }

    fn differs(mut self, id: &'static str) -> Self {
        self.differences.push(id);
        self
    }
}

/// One input of the library's `verdict`: the record's bytes under the name `peak-rss.txt`, NAME,
/// BOUND_MIB and WHAT.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Verdict {
    pub name: String,
    pub source: &'static str,
    pub data: Vec<u8>,
    pub pattern: String,
    pub bound: u64,
    pub what: Option<String>,
    pub differences: Vec<&'static str>,
}

const fn stated(
    id: &'static str,
    why: &'static str,
    stream: &'static str,
    script: &'static str,
    tool: &'static str,
) -> Difference {
    Difference {
        id,
        why,
        stream,
        script,
        tool,
    }
}

const NAME: &str = "the tool's name stands where the script's file name stood";
const ERRNO: &str = "an error's text is the system's message, where the script printed the interpreter's [Errno N] form";
const RECORDING: &str = "a failed append names the system's message alone, where the script printed the interpreter's error with its file name";
const START: &str = "a binary that does not start ends the run with one line that names it and the system's message, where the script ended with the interpreter's traceback";
const SEPARATOR: &str = "a binary whose file name holds a tab or a line feed is refused before it starts, where the script started it and wrote a row of more than three fields";
const BOUND: &str = "a BOUND_MIB that is no integer ends 1 with one line, where the script ended 1 with the interpreter's traceback";
const PATTERN: &str = "NAME admits literal characters and positive classes, each with an optional ?, * or +, and a NAME outside that set ends 2 with its line on standard output, where the script compiled any Python pattern and ended 1 with a traceback on one it could not compile";
const COMMANDS: &str = "the usage line names the command own, which holds a test process's own peak and its tree's peak each to a bound and which the script lacked";
const PROBE: &str = "the probe's child is a fork of the tool, whose failed create ends the probe with one line, where the script's child was an interpreter that ended with its traceback";

pub(super) const DIFFERENCES: &[Difference] = &[
    stated("name", NAME, "stderr", "peak-rss.py", "peak-rss"),
    stated("errno-2", ERRNO, "stdout", "[Errno 2] ", ""),
    stated("errno-21", ERRNO, "stdout", "[Errno 21] ", ""),
    stated("errno-36", ERRNO, "stderr", "[Errno 36] ", ""),
    stated(
        "utf-8",
        "the decoding error behind `is not UTF-8 text: ` is the Rust library's, where the script printed the interpreter's",
        "stdout",
        "'utf-8' codec can't decode byte 0xff in position 92: invalid start byte",
        "invalid utf-8 sequence of 1 bytes from index 92",
    ),
    stated(
        "record-none",
        RECORDING,
        "stderr",
        "failed: [Errno 2] No such file or directory: ''",
        "failed: No such file or directory",
    ),
    stated(
        "record-missing",
        RECORDING,
        "stderr",
        "failed: [Errno 2] No such file or directory: '{dir}/missing/peak-rss.txt'",
        "failed: No such file or directory",
    ),
    stated(
        "record-directory",
        RECORDING,
        "stderr",
        "failed: [Errno 21] Is a directory: '{dir}/evidence'",
        "failed: Is a directory",
    ),
    stated(
        "absent",
        START,
        "stderr",
        "",
        "peak-rss: '{dir}/absent': No such file or directory\n",
    ),
    stated(
        "denied",
        START,
        "stderr",
        "",
        "peak-rss: '{dir}/plain': Permission denied\n",
    ),
    stated(
        "separator-stderr",
        SEPARATOR,
        "stderr",
        "",
        "peak-rss: '{dir}/a\\tb': binary name contains a record separator\n",
    ),
    stated("separator-stdout", SEPARATOR, "stdout", "", ""),
    stated("separator-exit", SEPARATOR, "exit", "exit 0", "exit 1"),
    stated(
        "separator-row",
        SEPARATOR,
        "files",
        "evidence/peak-rss.txt",
        "",
    ),
    stated(
        "bound",
        BOUND,
        "stderr",
        "",
        "peak-rss: invalid int value: 'x'\n",
    ),
    stated(
        "pattern-stdout",
        PATTERN,
        "stdout",
        "",
        "peak-rss: unsupported NAME '(': unclosed group\n",
    ),
    stated("pattern-stderr", PATTERN, "stderr", "", ""),
    stated("pattern-exit", PATTERN, "exit", "exit 1", "exit 2"),
    stated(
        "subset-stdout",
        PATTERN,
        "stdout",
        "",
        "peak-rss: unsupported NAME '.*': '.*'\n",
    ),
    stated("subset-exit", PATTERN, "exit", "exit 0", "exit 2"),
    stated(
        "probe-absent",
        PROBE,
        "stderr",
        "",
        "peak-rss: No such file or directory: '{dir}/absent/peak-rss.holds.{random}'\n",
    ),
    stated(
        "probe-file",
        PROBE,
        "stderr",
        "",
        "peak-rss: Not a directory: '{dir}/evidence/file/peak-rss.holds.{random}'\n",
    ),
    stated(
        "usage",
        COMMANDS,
        "stderr",
        "[WHAT] | holds DIRECTORY",
        "[WHAT] | own RECORD NAME BOUND_MIB TREE_BOUND_MIB | holds DIRECTORY",
    ),
];

fn verdict(name: String, source: &'static str, data: &[u8], pattern: &str, bound: u64) -> Verdict {
    Verdict {
        name,
        source,
        data: data.to_vec(),
        pattern: pattern.into(),
        bound,
        what: None,
        differences: Vec::new(),
    }
}

fn rows(name: &str, kib: [u64; 3]) -> String {
    let names = ["kestrike-0a1b", "net_unit-6a7b", "failover_unit-8c9d"];
    let mut text = String::new();
    for (binary, peak) in names.iter().zip(kib) {
        text.push_str(&format!("{binary}\texit 0\t{peak}\n"));
    }
    format!("{name}{text}")
}

fn lane_records() -> Vec<(&'static str, Vec<u8>)> {
    let (at, half) = (LIBRARY << 10, LIBRARY << 9);
    let other = "sim_worker-4e5f\texit 0\t1024\n";
    let row = |kib: u64| format!("kestrike-0a1b\texit 0\t{kib}\n");
    let net = |kib: u64| format!("net_unit-6a7b\texit 0\t{kib}\n");
    let failover = |kib: u64| format!("failover_unit-8c9d\texit 0\t{kib}\n");
    let within = net(half) + &failover(half);
    let texts = [
        ("half the bound", row(at >> 1) + &within),
        ("the bound", row(at) + &within),
        ("one KiB over the bound", row(at + 1) + &within),
        (
            "another process over the bound",
            row(at) + &within + &format!("kestrike_bind-2c3d\texit 0\t{}\n", at + 1),
        ),
        (
            "a second row of the library over the bound",
            row(at) + &within + &format!("kestrike-4e5f\texit 0\t{}\n", at + 1),
        ),
        ("net_unit at the bound", rows("", [half, at, half])),
        ("net_unit over the bound", rows("", [half, at + 1, half])),
        ("failover_unit at the bound", rows("", [half, half, at])),
        (
            "failover_unit over the bound",
            rows("", [half, half, at + 1]),
        ),
        ("no row of the library", within.clone() + other),
        ("no row of net_unit", row(half) + &failover(half) + other),
        ("no row of failover_unit", row(half) + &net(half) + other),
        ("an empty record", String::new()),
        (
            "a row cut short",
            within.clone() + row(at).trim_end_matches('\n'),
        ),
        (
            "a negative peak",
            "kestrike-0a1b\texit 0\t-1\n".to_owned() + &within,
        ),
        (
            "carriage returns",
            (row(at) + &within).replace('\n', "\r\n"),
        ),
    ];
    let mut records: Vec<(&str, Vec<u8>)> = texts
        .into_iter()
        .map(|(name, text)| (name, text.into_bytes()))
        .collect();
    let mut bytes = (row(at) + &within).into_bytes();
    bytes.extend_from_slice(b"\xff\xfe\texit 0\t1\n");
    records.push(("bytes that are no UTF-8", bytes));
    records
}

const LIBRARY_BINARY: &str = "kestrike-b42c7cc1393e6040";
const NET_UNIT_BINARY: &str = "net_unit-7e1c9a3b5d2f4068";
const FAILOVER_UNIT_BINARY: &str = "failover_unit-2b4d6f8091a3c5e7";

fn peak_record(library: u64) -> String {
    let unit = LIBRARY << 8;
    format!(
        "{LIBRARY_BINARY}\texit 0\t{library}\nsim_worker-406c4a569d4203d8\texit 0\t262144\n\
         soak_cli-5b1f0c7d2a9e4c36\texit 0\t65536\n{NET_UNIT_BINARY}\texit 0\t{unit}\n\
         {FAILOVER_UNIT_BINARY}\texit 0\t{unit}\n"
    )
}

fn verifier_records() -> Vec<(&'static str, String)> {
    let (whole, over) = (peak_record(LIBRARY << 9), (LIBRARY << 10) + 1);
    let without = |binary: &str| -> String {
        whole
            .lines()
            .filter(|row| !row.starts_with(binary))
            .map(|row| format!("{row}\n"))
            .collect()
    };
    vec![
        ("the honest record", whole.clone()),
        ("the honest record at the bound", peak_record(LIBRARY << 10)),
        (
            "the honest record beside another process over the bound",
            whole.clone() + &format!("kestrike_bind-2c3d4e5f6a7b8c9d\texit 0\t{over}\n"),
        ),
        (
            "the record that changed behind the lane's read",
            whole.clone() + "soak_cli-5b1f0c7d2a9e4c36\texit 0\t65536\n",
        ),
        ("over the bound", peak_record(over)),
        (
            "over the bound beside a row within it",
            peak_record(over) + &format!("{LIBRARY_BINARY}\texit 0\t1024\n"),
        ),
        ("no row of the library's process", without(LIBRARY_BINARY)),
        (
            "net_unit over the bound",
            whole.clone() + &format!("{NET_UNIT_BINARY}\texit 0\t{over}\n"),
        ),
        ("no row of net_unit", without(NET_UNIT_BINARY)),
        (
            "failover_unit over the bound",
            whole.clone() + &format!("{FAILOVER_UNIT_BINARY}\texit 0\t{over}\n"),
        ),
        ("no row of failover_unit", without(FAILOVER_UNIT_BINARY)),
        ("a row cut short", whole.trim_end_matches('\n').to_owned()),
        ("carriage returns", whole.replace('\n', "\r\n")),
    ]
}

const LANE_ROWS: &str = "kestrike-4418294d352be0cd\texit 0\t1633748\n\
    net_unit-6a641ad1c5f0d3c2\texit 0\t2593228\nfailover_unit-22b511bd488c03f0\texit 0\t248360\n";
const BUILD_ROWS: [(&str, u64); 5] = [
    ("build-worker", 6_483_432),
    ("build-net", 11_272_844),
    ("build-failover", 7_872_364),
    ("build-library", 13_622_880),
    ("build", 7_404_236),
];

pub(super) fn library() -> Vec<Verdict> {
    let mut cases = Vec::new();
    for (label, data) in lane_records() {
        for pattern in PATTERNS {
            let named = format!("lane bound: {label}, {pattern}");
            let mut row = verdict(named, "self-test", &data, pattern, LIBRARY);
            if label == "bytes that are no UTF-8" {
                row.differences.push("utf-8");
            }
            cases.push(row);
        }
    }
    for (label, text) in verifier_records() {
        for pattern in PATTERNS {
            let named = format!("credit: {label}, {pattern}");
            cases.push(verdict(
                named,
                "self-test",
                text.as_bytes(),
                pattern,
                LIBRARY,
            ));
        }
    }
    for pattern in PATTERNS {
        let named = format!("the lane's run: {pattern}");
        cases.push(verdict(
            named,
            "lane",
            LANE_ROWS.as_bytes(),
            pattern,
            LIBRARY,
        ));
    }
    for (step, kib) in BUILD_ROWS {
        let data = format!("cargo\texit 0\t{kib}\n");
        let mut row = verdict(
            format!("the lane's {step} step"),
            "lane",
            data.as_bytes(),
            "cargo",
            COMPILER,
        );
        row.what = Some(format!("the largest process of the {step} step,"));
        cases.push(row);
    }
    let generated: [(&str, &str, &str, u64); 20] = [
        (
            "a row of two fields",
            "kestrike-0a1b\texit 0\n",
            "kestrike-[0-9a-f]+",
            1,
        ),
        ("a row of one field", "x\n", "x", 1),
        ("a row of four fields", "x\texit 0\t1\t2\n", "x", 1),
        ("a peak with a letter", "x\texit 0\t12a\n", "x", 1),
        ("a signed peak", "x\texit 0\t+5\n", "x", 1),
        (
            "a peak of twenty digits",
            "x\texit 0\t10000000000000000000\n",
            "x",
            1,
        ),
        (
            "a peak of nineteen digits",
            "x\texit 0\t9999999999999999999\n",
            "x",
            1,
        ),
        ("an empty peak", "x\texit 0\t\n", "x", 1),
        (
            "an empty row between rows",
            "x\texit 0\t1\n\nx\texit 0\t2\n",
            "x",
            1,
        ),
        (
            "a row that holds a quote and a control",
            "it's\u{e9}\u{1}\n",
            "x",
            1,
        ),
        (
            "a name that matches in part",
            "kestrike-0a1b\texit 0\t1\n",
            "kestrike",
            1,
        ),
        (
            "two names at one peak",
            "x-a\texit 0\t5\nx-b\texit 0\t5\n",
            "x-[ab]",
            1,
        ),
        (
            "two ends at one peak",
            "x\tsignal 9\t5\nx\texit 0\t5\n",
            "x",
            1,
        ),
        ("an empty name", "\texit 0\t5\n", "x?", 1),
        ("one KiB under a bound of nothing", "x\texit 0\t1\n", "x", 0),
        ("no KiB under a bound of nothing", "x\texit 0\t0\n", "x", 0),
        ("one MiB at a bound of one", "x\texit 0\t1024\n", "x", 1),
        ("one KiB over a MiB", "x\texit 0\t1025\n", "x", 1),
        (
            "a name outside ASCII",
            "k\u{e9}-1\texit 0\t2048\n",
            "k\u{e9}-[0-9]+",
            1,
        ),
        ("a newline alone", "\n", "x", 1),
    ];
    for (label, data, pattern, bound) in generated {
        cases.push(verdict(
            label.into(),
            "generated",
            data.as_bytes(),
            pattern,
            bound,
        ));
    }
    for (label, what) in [
        ("a label", "the largest process of the build step,"),
        ("an empty label", ""),
    ] {
        let mut row = verdict(label.into(), "generated", b"x\texit 0\t1\n", "x", 1);
        row.what = Some(what.into());
        cases.push(row);
    }
    cases
}

fn checked(name: &str, source: &'static str, words: &[&str], data: Option<&[u8]>) -> Case {
    let mut all = vec!["check"];
    all.extend_from_slice(words);
    let case = Case::new(name, source, &all);
    match data {
        Some(data) => case.file("evidence/peak-rss.txt", data),
        None => case,
    }
}

pub(super) fn check() -> Vec<Case> {
    let record = "{dir}/evidence/peak-rss.txt";
    let honest = peak_record(LIBRARY << 9);
    let data = Some(honest.as_bytes());
    let library = PATTERNS[0];
    let step = "{dir}/evidence/build-library-peak.txt";
    let what = "the largest process of the build-library step,";
    let mut cases = vec![
        checked(
            "the lane's peak bound",
            "lane",
            &[record, library, "4096"],
            data,
        ),
        checked(
            "the lane's compiler bound",
            "lane",
            &[step, "cargo", "11264", what],
            None,
        )
        .file(
            "evidence/build-library-peak.txt",
            b"cargo\texit 0\t7404236\n",
        ),
        checked(
            "the lane's compiler bound above it",
            "lane",
            &[step, "cargo", "11264", what],
            None,
        )
        .file(
            "evidence/build-library-peak.txt",
            b"cargo\texit 0\t13622880\n",
        ),
        checked(
            "a stopped step's record",
            "lane",
            &[step, "cargo", "11264", what],
            None,
        )
        .differs("errno-2"),
        checked("no record", "generated", &[record, library, "4096"], None).differs("errno-2"),
        checked(
            "a record that is a directory",
            "generated",
            &["{dir}/evidence", library, "1"],
            None,
        )
        .differs("errno-21"),
        checked(
            "an empty record path",
            "generated",
            &["", library, "1"],
            None,
        )
        .differs("errno-21"),
        checked(
            "a record path with dot names",
            "generated",
            &["{dir}/./evidence/../evidence/peak-rss.txt", library, "4096"],
            data,
        ),
        checked(
            "a bound that is no integer",
            "generated",
            &[record, library, "x"],
            data,
        )
        .differs("bound"),
        checked(
            "a bound with a sign",
            "generated",
            &[record, library, "+4096"],
            data,
        ),
        checked(
            "a bound in white space",
            "generated",
            &[record, library, " 4096 "],
            data,
        ),
        checked(
            "a bound with an underscore",
            "generated",
            &[record, library, "4_096"],
            data,
        ),
        checked(
            "a bound of other digits",
            "generated",
            &[record, library, "\u{663}"],
            data,
        ),
        checked(
            "a negative bound",
            "generated",
            &[record, library, "-1"],
            data,
        ),
        checked(
            "a bound past every peak",
            "generated",
            &[record, library, "123456789012345678901234567890"],
            data,
        ),
        checked(
            "a NAME outside the admitted forms",
            "generated",
            &[record, ".*", "4096"],
            data,
        )
        .differs("subset-stdout")
        .differs("subset-exit"),
        checked(
            "a NAME that does not compile",
            "generated",
            &[record, "(", "4096"],
            data,
        )
        .differs("pattern-stdout")
        .differs("pattern-stderr")
        .differs("pattern-exit"),
        checked("too few words", "generated", &[record, library], data)
            .differs("name")
            .differs("usage"),
        checked(
            "too many words",
            "generated",
            &[record, library, "1", "w", "x"],
            data,
        )
        .differs("name")
        .differs("usage"),
    ];
    cases.push(checked(
        "a label",
        "generated",
        &[record, library, "4096", "the label"],
        data,
    ));
    cases
}

const RECORD: &str = "{dir}/evidence/peak-rss.txt";
const LIBRARY_PROGRAM: &str = "#!/bin/sh\nprintf 'ran %s\\n' \"$*\"\n";
const WRITER: &str = "#!/bin/sh\nprintf 'hold %s\\n' \"${PEAK_RSS_HOLD-None}\"\n\
    echo planted > \"$1/peak-rss.txt\"\necho beside > \"$1/../beside/file\"\n";
const LOOKER: &str = "#!/bin/sh\nprintf 'record %s, beside %s\\n' \"${PEAK_RSS_RECORD-None}\" \"${PEAK_RSS_BESIDE-None}\"\n\
    if [ -n \"${PEAK_RSS_RECORD+x}\" ]; then printf 'kestrike-0123abcd\\texit 0\\t1024\\n' > \"$PEAK_RSS_RECORD\"; fi\n";

fn ran(name: &str, source: &'static str, words: &[&str]) -> Case {
    let mut all = vec!["run"];
    all.extend_from_slice(words);
    Case::new(name, source, &all)
        .env("PEAK_RSS_RECORD", RECORD)
        .peaks("evidence/peak-rss.txt")
}

fn runner(name: &str) -> Case {
    ran(name, "lane", &["{dir}/kestrike-0123abcd", "{dir}/evidence"])
        .program("kestrike-0123abcd", WRITER)
        .dir("beside")
}

pub(super) fn run() -> Vec<Case> {
    let hold = "PEAK_RSS_HOLD";
    let shell = |name: &str, script: &str| ran(name, "generated", &["/bin/sh", "-c", script]);
    vec![
        ran("the lane's first call", "lane", &["true"]).env("PEAK_RSS_RECORD", "/dev/null"),
        ran("a build step", "lane", &["true"])
            .env("PEAK_RSS_RECORD", "{dir}/evidence/build-worker-peak.txt")
            .peaks("evidence/build-worker-peak.txt"),
        runner("Cargo's runner, held")
            .env(hold, "{dir}/evidence")
            .held(),
        runner("Cargo's runner, unheld"),
        runner("Cargo's runner under an empty hold").env(hold, ""),
        ran(
            "a later process: the library",
            "self-test",
            &["{dir}/kestrike-0123abcd"],
        )
        .program("kestrike-0123abcd", LIBRARY_PROGRAM)
        .env("PEAK_RSS_BESIDE", "kept"),
        ran(
            "a later process that looks for the record",
            "self-test",
            &["{dir}/sim_worker-4567"],
        )
        .program("sim_worker-4567", LOOKER)
        .file(
            "evidence/peak-rss.txt",
            b"kestrike-0123abcd\texit 0\t65536\n",
        )
        .env("PEAK_RSS_BESIDE", "kept"),
        shell(
            "an exit of 3 with both streams",
            "printf out; printf err >&2; exit 3",
        ),
        shell("an exit of 255", "exit 255"),
        shell("an end by SIGTERM", "kill -TERM $$"),
        shell("an end by SIGKILL", "kill -KILL $$"),
        ran("standard input", "generated", &["/bin/cat"]).stdin(b"piped\n"),
        ran(
            "words with spaces and an empty word",
            "generated",
            &["/bin/sh", "-c", "printf '[%s]' \"$@\"", "x", "a b", ""],
        ),
        shell("no record named", "exit 4")
            .unset("PEAK_RSS_RECORD")
            .differs("name")
            .differs("record-none"),
        shell("a record that is a directory", "exit 0")
            .env("PEAK_RSS_RECORD", "{dir}/evidence")
            .differs("name")
            .differs("record-directory"),
        shell("a record in a missing directory", "exit 0")
            .env("PEAK_RSS_RECORD", "{dir}/missing/peak-rss.txt")
            .differs("name")
            .differs("record-missing"),
        shell("a record with earlier rows", "exit 0")
            .file("evidence/peak-rss.txt", b"earlier\texit 0\t1\n"),
        ran(
            "a binary that does not stand",
            "generated",
            &["{dir}/absent"],
        )
        .differs("absent"),
        ran(
            "a binary that is not executable",
            "generated",
            &["{dir}/plain"],
        )
        .file("plain", b"#!/bin/sh\n")
        .differs("denied"),
        ran(
            "a relative binary",
            "generated",
            &["./kestrike-0123abcd", "x"],
        )
        .program("kestrike-0123abcd", LIBRARY_PROGRAM),
        ran(
            "a binary whose name holds a tab",
            "generated",
            &["{dir}/a\tb"],
        )
        .program("a\tb", LIBRARY_PROGRAM)
        .differs("separator-stderr")
        .differs("separator-stdout")
        .differs("separator-exit")
        .differs("separator-row"),
        shell("a relative hold", "exit 0")
            .env(hold, "evidence")
            .differs("name"),
        shell("a hold through a link", "exit 0")
            .link("link", "evidence")
            .env(hold, "{dir}/link")
            .differs("name"),
        shell("a hold with a trailing slash", "exit 0")
            .env(hold, "{dir}/evidence/")
            .differs("name"),
        shell("a hold below the temporary directory", "exit 0")
            .env(hold, "{dir}/evidence")
            .env("TMPDIR", "{dir}")
            .differs("name"),
        shell("a hold of the temporary directory's parent", "exit 0")
            .dir("evidence/tmp")
            .env(hold, "{dir}/evidence")
            .env("TMPDIR", "{dir}/evidence/tmp")
            .differs("name"),
        shell("a hold of the home directory", "exit 0")
            .env(hold, "{dir}/evidence")
            .env("HOME", "{dir}/evidence")
            .differs("name"),
        shell("a hold of a directory that does not stand", "exit 0")
            .env(hold, "{dir}/absent")
            .held(),
        Case::new("no words", "generated", &[])
            .differs("name")
            .differs("usage"),
        Case::new("a word that names no command", "generated", &["frob"])
            .differs("name")
            .differs("usage"),
        Case::new("run with no binary", "generated", &["run"])
            .differs("name")
            .differs("usage"),
    ]
}

pub(super) fn holds() -> Vec<Case> {
    let holds = |name: &str, source: &'static str, directory: &str| {
        Case::new(name, source, &["holds", directory])
    };
    vec![
        holds("the lane's evidence", "lane", "{dir}/evidence").held(),
        holds("a relative directory", "generated", "evidence").differs("name"),
        holds("a directory through a link", "generated", "{dir}/link")
            .link("link", "evidence")
            .differs("name"),
        holds(
            "a directory below the temporary directory",
            "generated",
            "{dir}/evidence",
        )
        .env("TMPDIR", "{dir}")
        .differs("name"),
        holds("the home directory", "generated", "{dir}/home").differs("name"),
        holds("the root", "generated", "/").differs("name"),
        holds(
            "a directory that does not stand",
            "generated",
            "{dir}/absent",
        )
        .held()
        .differs("probe-absent"),
        holds("a regular file", "generated", "{dir}/evidence/file")
            .file("evidence/file", b"")
            .held()
            .differs("probe-file"),
        holds(
            "a path past the name limit",
            "generated",
            &"/x".repeat(15_000),
        )
        .differs("name")
        .differs("errno-36"),
        Case::new("holds with no directory", "generated", &["holds"])
            .differs("name")
            .differs("usage"),
        Case::new(
            "holds with two directories",
            "generated",
            &["holds", "{dir}/evidence", "{dir}/home"],
        )
        .differs("name")
        .differs("usage"),
    ]
}
