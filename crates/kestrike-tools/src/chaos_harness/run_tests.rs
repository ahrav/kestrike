use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use super::*;
use crate::chaos_harness::tests::alone;
use crate::chaos_judges::core::evidence_support::object;
use crate::chaos_judges::core::row_digest;
use crate::chaos_judges::core::values::member;
use crate::fixtures::tests::script;
use crate::paths::tests::Scratch;

const JUDGES: [Judge<'static>; 2] = [
    Judge {
        tool: "chaos-judge-validity",
        digest: "the validity digest",
    },
    Judge {
        tool: "chaos-judge-invariant",
        digest: "the invariant digest",
    },
];

const SCENARIO: &str = r#"{"id": "ks-upload", "judge": "chaos-judge-validity ks-upload",
  "load": {"reference": "upload; no figure", "workers": 2, "batch_s": 3, "for_s": 4, "count_restarts": 1},
  "deadline_s": 600, "invariants": ["ks-one"]}"#;
const INVARIANT: &str = r#"{"id": "ks-one", "judge": "chaos-judge-invariant ks-one",
  "control": {"expect": "the rule text"}}"#;

const CAMPAIGN: &str = r#"#!/bin/sh
name=$1; [ "$name" = sim ] && name=listing
echo "$*" >> "$HOME/args.$name"
echo "${SECRET-unset}|${CAMPAIGN_CGROUP_ROOT-unset}" > "$HOME/environ.$name"
[ -f "$HOME/act.$name" ] && . "$HOME/act.$name"
[ -f "$HOME/out.$name" ] && /usr/bin/cat "$HOME/out.$name"
exit "$(/usr/bin/cat "$HOME/exit.$name" 2>/dev/null || echo 0)"
"#;

const JUDGE: &str = r#"#!/bin/sh
started=$(/usr/bin/sed -n 's/^  "started": "\(.*\)",$/\1/p' "$5/run.json")
evidence=$(cd "$5" && for f in *; do
  /usr/bin/printf '"%s": "%s", ' "$f" "$(/usr/bin/sha256sum "$f" | /usr/bin/cut -d' ' -f1)"; done)
[ -f "$STAND/receipt.$3" ] && /usr/bin/sed -e "s|@STARTED@|$started|g" \
  -e "s|@EVIDENCE@|{${evidence%, }}|" "$STAND/receipt.$3" > "$7"
echo "$3 was judged by $2 under $1"
echo "$PWD|$5|$7" > "$STAND/places.$3"
exit "$(/usr/bin/cat "$STAND/exit.$3" 2>/dev/null || echo 0)"
"#;

struct Bench {
    scratch: Scratch,
    program: Vec<OsString>,
    top: PathBuf,
    /// The directory `CAMPAIGN_CGROUP_ROOT` names in the harness's variables.
    variable: &'static str,
}

/// `Seen` keeps what it is given and, at its first write that holds a byte, the run record and the
/// names of the kept receipts as they then stand.
struct Seen {
    top: PathBuf,
    first: Option<(String, Vec<String>)>,
    bytes: Vec<u8>,
}

impl Seen {
    fn standing(top: &Path) -> (String, Vec<String>) {
        let record = fs::read_to_string(top.join("chaos/runs/run-1/run.json")).unwrap_or_default();
        let receipts = fs::read_dir(top.join("chaos/receipts/run-1"));
        let named = |entry: io::Result<fs::DirEntry>| entry.ok()?.file_name().into_string().ok();
        let mut names: Vec<String> = receipts.into_iter().flatten().filter_map(named).collect();
        names.sort();
        (record, names)
    }
}

impl Write for Seen {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.first.is_none() && !bytes.is_empty() {
            self.first = Some(Self::standing(&self.top));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// `tree` opens the scratch directory `named` as a delegated cgroup root, which a case makes with a
/// `cgroup.procs` of its own.
fn tree(named: &OsStr) -> Result<Root, Text> {
    let handle = File::open(named).map_err(|error| Text::from(error.to_string()))?;
    Root::admitted(handle, PathBuf::from(named))
}

impl Bench {
    fn new() -> Self {
        let scratch = Scratch::new("chaos-harness-run");
        let at = |name: &str| scratch.0.join(name);
        for directory in ["top", "top/chaos", "stand", "archive", "roots", "cgroup"] {
            fs::create_dir(at(directory)).expect("the directory is new");
        }
        let ledger = format!(r#"{{"invariants": [{INVARIANT}], "scenarios": [{SCENARIO}]}}"#);
        fs::write(at("top/chaos/ledger.json"), ledger).expect("the ledger");
        fs::write(at("archive/build"), b"the build\n").expect("the build record");
        fs::write(at("cgroup/cgroup.procs"), b"").expect("the root's procs");
        script(&at("campaign"), CAMPAIGN);
        script(&at("judge"), JUDGE);
        let program = vec![at("judge").into_os_string(), OsString::from("the-top")];
        let top = at("top");
        let bench = Self {
            scratch,
            program,
            top,
            variable: "cgroup",
        };
        bench.set(
            "out.listing",
            r#"{"capabilities": "profile: upload class=live\n"}"#,
        );
        bench.set(
            "out.sweep-status",
            r#"{"elapsed_s": 4.5, "profiles": {"upload": {"next": 9}}}"#,
        );
        bench.set("out.confirm", r#"{"dispatch": "queue_empty"}"#);
        bench.set("out.findings", r#"{"findings": []}"#);
        bench.set("act.sweep", r#"/usr/bin/mkdir "$3""#);
        for (row, outcome) in [("ks-upload", "held"), ("ks-one", "held")] {
            bench.receipt(row, outcome, "live", "");
        }
        bench
    }

    fn at(&self, name: &str) -> PathBuf {
        self.scratch.0.join(name)
    }

    fn set(&self, name: &str, text: &str) {
        fs::write(self.at("stand").join(name), text).expect("the stand-in's control file");
    }

    fn file(&self, name: &str) -> String {
        fs::read_to_string(self.at(name)).unwrap_or_else(|_| String::from("<absent>"))
    }

    /// `receipt` sets the receipt the stand-in judge of `row` writes: the judgement's binding with
    /// `outcome`, in which the judge fills the evidence map and the run's start.
    fn receipt(&self, row: &str, outcome: &str, mode: &str, defect: &str) {
        let tool = if row == "ks-upload" {
            JUDGES[0]
        } else {
            JUDGES[1]
        };
        let scenario = format!(r#""ks-upload": "{}""#, row_digest(&object(SCENARIO)));
        let own = format!(r#""ks-one": "{}", "#, row_digest(&object(INVARIANT)));
        let own = if row == "ks-upload" { "" } else { &own };
        let build = sha256(&self.at("archive/build")).expect("the build's digest");
        let text = format!(
            r#"{{"key": {{"row": "{row}", "scenario": "ks-upload", "mode": "{mode}", "defect": "{defect}",
 "command": ["{name}", "{row}"], "evidence": @EVIDENCE@, "system_build": "{build}",
 "harness": {{"chaos-run-scenario": "the harness digest"}}, "judge": {{"{name}": "{digest}"}},
 "rows": {{{own}{scenario}}}, "outcome": "{outcome}", "detail": "a run broke the rule text"}},
 "run": {{"run_id": "run-1", "started": "@STARTED@", "judged": "@STARTED@"}}}}"#,
            name = tool.tool,
            digest = tool.digest,
        );
        self.set(&format!("receipt.{row}"), &text);
    }

    fn harness(&self, args: &[&str]) -> (u8, String, String) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = self.harness_into(args, &mut out, &mut err);
        let text = |bytes| String::from_utf8(bytes).expect("the harness writes UTF-8");
        (code, text(out), text(err))
    }

    fn harness_into(&self, args: &[&str], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
        let top = self.top.clone();
        let start = Start {
            top: &top,
            tool: "chaos-run-scenario",
            digest: "the harness digest",
            judges: &JUDGES,
            program: &self.program,
        };
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        let variable =
            |name: &str, path: &str| (OsString::from(name), self.at(path).into_os_string());
        let environ = vec![
            variable("HOME", "stand"),
            variable("STAND", "stand"),
            variable("CAMPAIGN_CGROUP_ROOT", self.variable),
            (
                OsString::from("SECRET"),
                OsString::from("kept from campaign"),
            ),
        ];
        run_under(
            &start,
            &args,
            &environ,
            tree,
            crate::chaos_harness::tests::built,
            out,
            err,
        )
    }

    fn paths(&self) -> [String; 3] {
        ["archive", "campaign", "roots"]
            .map(|name| self.at(name).to_str().expect("a UTF-8 path").to_owned())
    }

    fn run(&self, more: &[&str]) -> (u8, String, String) {
        let [archive, campaign, roots] = self.paths();
        let mut args = vec!["ks-upload", "run-1", "--archive", &archive];
        args.extend(["--campaign", &campaign, "--roots", &roots]);
        args.extend(more);
        self.harness(&args)
    }

    fn record(&self) -> Object {
        object(&self.file("top/chaos/runs/run-1/run.json"))
    }
}

fn refusal(bench: &Bench, args: &[&str]) -> String {
    let (code, out, err) = bench.harness(args);
    assert_eq!((code, out.as_str()), (2, ""), "{args:?}: {err}");
    err
}

#[test]
fn a_dry_run_checks_the_ledger_the_scenario_and_the_run_id_and_makes_nothing() {
    let bench = Bench::new();
    let (code, out, err) = bench.harness(&["ks-upload", "run-1", "--dry-run"]);
    let line = "ks-upload: would sweep upload into chaos/runs/run-1\n";
    assert_eq!((code, out.as_str(), err.as_str()), (0, line, ""));
    let (code, out, _) = bench.harness(&["--dry-run", "--control", "k9", "ks-upload", "run-1"]);
    assert_eq!((code, out.as_str()), (0, line));
    assert!(!bench.at("top/chaos/runs").exists() && !bench.at("top/chaos/receipts").exists());
}

#[test]
fn a_start_is_refused_with_exit_2_for_each_argument_run_id_and_ledger_it_cannot_take() {
    let mut bare = Bench::new();
    for program in [Vec::new(), vec![OsString::from("judge")]] {
        bare.program = program;
        let (code, out, err) = bare.harness(&["ks-upload", "run-1", "--dry-run"]);
        let line = "ks-upload: would sweep upload into chaos/runs/run-1\n";
        assert_eq!(
            (code, out.as_str(), err.as_str()),
            (0, line, ""),
            "the script refuses no dry run for the judges' program"
        );
    }
    let bench = Bench::new();
    let (code, out, err) = bench.harness(&["--help"]);
    let help = "usage: chaos-run-scenario [-h] [--control DEFECT] [--archive ARCHIVE]\n\
                \x20                         [--campaign CAMPAIGN] [--roots ROOTS]\n\
                \x20                         [--cgroup-root CGROUP_ROOT] [--dry-run]\n\
                \x20                         scenario run-id\n\
                \n\
                Run one chaos scenario as one campaign sweep and judge it.\n\
                \n\
                positional arguments:\n\
                \x20 scenario\n\
                \x20 run-id\n\
                \n\
                optional arguments:\n\
                \x20 -h, --help            show this help message and exit\n\
                \x20 --control DEFECT      run as a control of this defect\n\
                \x20 --archive ARCHIVE     the simulation archive that campaign sim archive wrote\n\
                \x20 --campaign CAMPAIGN   the campaign binary\n\
                \x20 --roots ROOTS         the directory the new sweep root <roots>/<run-id> and\n\
                \x20                       the harness's directory <roots>/<run-id>.harness are\n\
                \x20                       made in; neither may exist\n\
                \x20 --cgroup-root CGROUP_ROOT\n\
                \x20                       the delegated cgroup root; default:\n\
                \x20                       $CAMPAIGN_CGROUP_ROOT\n\
                \x20 --dry-run             check the ledger, the scenario and the run id, then\n\
                \x20                       stop\n";
    assert_eq!(
        (code, out.as_str(), err.as_str()),
        (2, help, ""),
        "the script's argument reader prints this help for a tool of this name"
    );
    let (code, out, err) = bench.harness(&[]);
    let usage = help.split("\n\n").next().expect("the usage block");
    let rule = "chaos-run-scenario: error: the following arguments are required: scenario, run-id";
    assert_eq!(
        (code, out.as_str(), err),
        (2, "", format!("{usage}\n{rule}\n"))
    );
    let (code, out, _) = bench.harness(&["ks-upload", "--dry-run", "--", "run-1"]);
    let line = "ks-upload: would sweep upload into chaos/runs/run-1\n";
    assert_eq!(
        (code, out.as_str()),
        (0, line),
        "the run id stands behind the end of the options"
    );
    let dry = |args: &[&str]| refusal(&bench, &[args, &["--dry-run"]].concat());
    assert_eq!(
        dry(&["ks-other", "run-1"]),
        "run_scenario: no scenario 'ks-other' in chaos/ledger.json\n"
    );
    assert_eq!(
        dry(&["ks-upload", "Run_1"]),
        "run_scenario: run id 'Run_1' is no id: lowercase letters and digits joined by single hyphens\n"
    );
    assert_eq!(
        dry(&["ks-upload", "run-1", "--control", "K9"]),
        "run_scenario: defect 'K9' is no profile name or label: lowercase letters and digits joined by \
         single hyphens\n"
    );
    let usage = format!("{usage}\n");
    let error = |words: &str| format!("{usage}chaos-run-scenario: error: {words}\n");
    assert_eq!(
        dry(&[]),
        error("the following arguments are required: scenario, run-id")
    );
    assert_eq!(
        dry(&["ks-upload"]),
        error("the following arguments are required: run-id")
    );
    assert_eq!(
        dry(&["ks-upload", "run-1", "more"]),
        error("unrecognized arguments: more")
    );
    assert_eq!(
        dry(&["ks-upload", "run-1", "--dry"]),
        error("unrecognized arguments: --dry")
    );
    assert_eq!(
        dry(&["ks-upload", "--bogus", "run-1"]),
        error("unrecognized arguments: --bogus"),
        "an unknown option ahead of the run id is no run id"
    );
    assert_eq!(
        refusal(&bench, &["ks-upload", "run-1"]),
        "run_scenario: a run needs --archive, --campaign and --roots\n"
    );
    fs::write(bench.at("top/chaos/ledger.json"), b"{").expect("the ledger");
    assert!(
        dry(&["ks-upload", "run-1"]).starts_with("run_scenario: cannot read chaos/ledger.json: ")
    );
}

/// The harness reports a missing run id with Python 3.9.25's `TypeError` words for a pattern
/// matched on `None`, once the ledger holds the scenario.
#[test]
fn two_separators_leave_no_run_id_and_the_harness_fails_with_the_scripts_type_error() {
    let bench = Bench::new();
    assert_eq!(
        refusal(&bench, &["ks-upload", "--", "--"]),
        "run_scenario: the harness failed: TypeError: expected string or bytes-like object\n"
    );
    assert_eq!(
        refusal(&bench, &["ks-other", "--", "--"]),
        "run_scenario: no scenario 'ks-other' in chaos/ledger.json\n"
    );
    let rule = "is no id: lowercase letters and digits joined by single hyphens";
    let given: [&[&str]; 2] = [
        &["ks-upload", "--dry-run", "--", "--"],
        &["ks-upload", "--control", "K9", "--", "--"],
    ];
    for args in given {
        assert_eq!(
            refusal(&bench, args),
            format!("run_scenario: run id '--' {rule}\n"),
            "{args:?}"
        );
    }
    assert!(!bench.at("top/chaos/runs").exists() && !bench.at("top/chaos/receipts").exists());
}

#[test]
fn a_run_id_whose_directory_or_staging_directory_stands_names_an_earlier_run() {
    for (taken, shown) in [
        ("runs/run-1", "chaos/runs/run-1"),
        ("receipts/run-1", "chaos/receipts/run-1"),
        ("receipts/.run-1.staging", "chaos/receipts/.run-1.staging"),
    ] {
        let bench = Bench::new();
        fs::create_dir_all(bench.at("top/chaos").join(taken)).expect("the earlier run's directory");
        let rule = format!("run_scenario: run id run-1 names an earlier run: {shown} exists\n");
        assert_eq!(refusal(&bench, &["ks-upload", "run-1", "--dry-run"]), rule);
        assert_eq!(bench.run(&[]).2, rule, "a full run refuses the id too");
    }
    let bench = Bench::new();
    fs::create_dir(bench.at("top/chaos/runs")).expect("the runs directory");
    symlink("absent", bench.at("top/chaos/runs/run-1")).expect("a dangling link");
    let refused = refusal(&bench, &["ks-upload", "run-1", "--dry-run"]);
    assert!(
        refused.ends_with("names an earlier run: chaos/runs/run-1 exists\n"),
        "{refused}"
    );
    let bench = Bench::new();
    fs::create_dir(bench.at("elsewhere")).expect("a directory outside the tree");
    symlink(bench.at("elsewhere"), bench.at("top/chaos/runs")).expect("the link");
    assert_eq!(
        refusal(&bench, &["ks-upload", "run-1", "--dry-run"]),
        "run_scenario: chaos/runs is a symbolic link: evidence and receipts are written inside the \
         repository\n"
    );
    let bench = Bench::new();
    fs::create_dir(bench.at("elsewhere")).expect("a directory outside the tree");
    symlink(bench.at("elsewhere"), bench.at("top/chaos/receipts")).expect("the link");
    assert_eq!(
        refusal(&bench, &["ks-upload", "run-1", "--dry-run"]),
        "run_scenario: chaos/receipts is a symbolic link: evidence and receipts are written inside the \
         repository\n"
    );
}

#[test]
fn a_run_is_refused_ahead_of_any_directory_for_each_path_it_cannot_take() {
    let bench = Bench::new();
    let refused = |more: &[&str]| {
        let (code, out, err) = bench.run(more);
        assert_eq!((code, out.as_str()), (2, ""), "{err}");
        assert!(
            !bench.at("top/chaos/runs").exists(),
            "a refused run made a directory"
        );
        err
    };
    let empty = bench.at("stand");
    let empty = empty.to_str().expect("a UTF-8 path");
    assert_eq!(
        refused(&["--archive", empty]),
        format!(
            "run_scenario: {empty} holds no build record: --archive names what campaign sim archive wrote\n"
        )
    );
    let build = bench.at("archive/build");
    let build = build.to_str().expect("a UTF-8 path");
    assert_eq!(
        refused(&["--campaign", build]),
        format!("run_scenario: {build} is no executable file\n")
    );
    assert_eq!(
        refused(&["--roots", build]),
        "run_scenario: --roots names a directory\n"
    );
    let folder = bench.at("archive");
    let folder = folder.to_str().expect("a UTF-8 path");
    assert_eq!(
        refused(&["--campaign", folder]),
        format!("run_scenario: {folder} is no executable file\n"),
        "a directory the caller may search is no executable file"
    );
    let [archive, campaign, roots] = bench.paths();
    let given = [
        ["--archive", &archive],
        ["--campaign", &campaign],
        ["--roots", &roots],
    ];
    for left_out in 0..given.len() {
        let mut args = vec!["ks-upload", "run-1"];
        let kept = (0..given.len()).filter(|&at| at != left_out);
        args.extend(kept.flat_map(|at| given[at]));
        assert_eq!(
            refusal(&bench, &args),
            "run_scenario: a run needs --archive, --campaign and --roots\n",
            "without {}",
            given[left_out][0]
        );
    }
    for (name, link) in [
        ("run-1", false),
        ("run-1", true),
        ("run-1.harness", false),
        ("run-1.harness", true),
    ] {
        let entry = bench.at("roots").join(name);
        if link {
            symlink("absent", &entry).expect("a dangling link");
        } else {
            fs::create_dir(&entry).expect("the directory");
        }
        let taken = refused(&[]);
        assert!(
            taken.ends_with("run-1.harness exists: a run sweeps a new root\n"),
            "{name}, a link: {link}: {taken}"
        );
        if link {
            fs::remove_file(&entry).expect("the link");
        } else {
            fs::remove_dir(&entry).expect("the directory");
        }
    }
    fs::remove_file(bench.at("cgroup/cgroup.procs")).expect("the root's procs");
    let cgroup = refused(&[]);
    assert!(
        cgroup.contains(" holds no cgroup.procs: --cgroup-root names a delegated cgroup"),
        "{cgroup}"
    );
}

#[test]
fn a_top_given_through_a_link_is_resolved_once_for_the_judges_paths() {
    let name = "a_top_given_through_a_link_is_resolved_once_for_the_judges_paths";
    if !alone(module_path!(), name) {
        return;
    }
    let mut bench = Bench::new();
    std::os::unix::fs::symlink(bench.at("top"), bench.at("link")).expect("the link");
    bench.top = bench.at("link");
    let (code, _, err) = bench.run(&[]);
    assert_eq!((code, err.as_str()), (0, ""));
    let top = fs::canonicalize(bench.at("top")).expect("the top");
    let top = top.display();
    assert_eq!(
        bench.file("stand/places.ks-upload"),
        format!(
            "{top}|{top}/chaos/runs/run-1|{top}/chaos/receipts/.run-1.staging/ks-upload.json\n"
        ),
        "the judge runs in the resolved top and takes its paths under it"
    );
}

#[test]
fn a_complete_run_records_itself_writes_the_evidence_and_keeps_each_judges_receipt() {
    let name = "a_complete_run_records_itself_writes_the_evidence_and_keeps_each_judges_receipt";
    if !alone(module_path!(), name) {
        return;
    }
    let bench = Bench::new();
    let first = r#"/usr/bin/cp "${HOME%/stand}/top/chaos/runs/run-1/run.json" "$HOME/first.json" || exit 9"#;
    bench.set("act.listing", first);
    let made = r#"/usr/bin/mkdir "$3"; echo '{"build": "the root build"}' > "$3/sweep.json""#;
    bench.set("act.sweep", made);
    let (code, out, err) = bench.run(&[]);
    assert_eq!(err, "");
    assert_eq!(
        out,
        "ks-upload was judged by chaos-judge-validity under the-top\nks-one was judged by \
         chaos-judge-invariant under the-top\nks-upload: held\nks-one: held\n"
    );
    assert_eq!(code, 0);
    let record = bench.record();
    let shown = |name: &str| json::text(record.get(name).expect("the record's member"));
    assert_eq!(shown("complete"), "true");
    for (name, value) in [
        ("schema", "1"),
        ("run_id", r#""run-1""#),
        ("campaign", r#""run-1""#),
        ("scenario", r#""ks-upload""#),
        ("mode", r#""live""#),
        ("defect", r#""""#),
        ("profiles", r#"["upload"]"#),
        ("counts", r#"{"restarts":1}"#),
        ("workers", "2"),
        ("batch_s", "3"),
        ("for_s", "4"),
        ("deadline_s", "600"),
        (
            "listing",
            r#"{"upload":{"class":"live","cluster":false,"fails":null}}"#,
        ),
        ("listing_exit", "0"),
        ("sweep_exit", "0"),
        ("status_exit", "0"),
        ("status_refusal", "null"),
        ("confirm_exit", "0"),
        ("confirm_dispatch", r#""queue_empty""#),
        ("findings_exit", "0"),
        ("runs", r#"{"upload":{"first":0,"next":9}}"#),
        (
            "restored",
            r#"{"archive_verified":true,"cause":null,"left_a_process":0}"#,
        ),
        ("sweep_elapsed_s", "4.5"),
        ("deadline_fired", "false"),
        ("signal", "null"),
        ("error", "null"),
        ("harness", r#"{"chaos-run-scenario":"the harness digest"}"#),
        ("root_build", r#""the root build""#),
        ("environment", r#"["CAMPAIGN_CGROUP_ROOT","HOME"]"#),
        (
            "constants",
            r#"{"checkpoint_bytes":16777216,"judge_wait_s":600,"ledger_bytes":16777216,"line_bytes":16777216,"output_bytes":268435456,"poll_s":0.5,"receipt_bytes":16777216,"stop_wait_s":120}"#,
        ),
    ] {
        assert_eq!(shown(name), value, "{name}");
    }
    assert_eq!(
        shown("scenario_row"),
        format!(r#""{}""#, row_digest(&object(SCENARIO)))
    );
    let interpreter = format!(r#""chaos-run-scenario {}""#, env!("CARGO_PKG_VERSION"));
    assert_eq!(shown("interpreter"), interpreter);
    let quoted = |path: PathBuf| format!(r#""{}""#, path.display());
    let (root, archive) = (bench.at("roots/run-1"), bench.at("archive"));
    assert_eq!(shown("root"), quoted(root.clone()));
    assert_eq!(shown("archive"), quoted(archive.clone()));
    assert_eq!(shown("cgroup_root"), quoted(bench.at("cgroup")));
    let build = sha256(&bench.at("archive/build")).expect("the build's digest");
    assert_eq!(shown("archive_build_after"), format!(r#""{build}""#));
    assert_eq!(shown("system_build"), format!(r#""{build}""#));
    let staged = bench.at("roots/run-1.harness/campaign");
    let words = format!(
        r#"["{}","sweep","--root","{}","--archive","{}","--campaign","run-1","--profiles","upload","--workers","2","--batch","3","--for","4","--set","restarts=1"]"#,
        staged.display(),
        root.display(),
        archive.display()
    );
    let commands = record.get("commands").expect("the commands");
    assert_eq!(json::text(member(commands, "sweep")), words);
    let seen = format!("unset|{}\n", bench.at("cgroup").display());
    for name in ["listing", "sweep", "sweep-status", "confirm", "findings"] {
        assert_eq!(
            bench.file(&format!("stand/environ.{name}")),
            seen,
            "{name} gets the admitted cgroup root and no variable outside the harness's list"
        );
    }
    let first = object(&bench.file("stand/first.json"));
    let early = |name: &str| json::text(first.get(name).expect("the first record's member"));
    assert_eq!(
        [
            early("complete"),
            early("listing_exit"),
            early("seconds"),
            early("commands")
        ],
        ["false", "null", "null", "{}"],
        "the record is on file with complete false when the first command starts"
    );
    let binary = sha256(&bench.at("campaign")).expect("the binary's digest");
    assert_eq!(
        shown("campaign_binary"),
        format!(
            r#"{{"path":"{}","sha256":"{binary}","sha256_after":"{binary}","source_sha256_after":"{binary}","staged":"{}"}}"#,
            bench.at("campaign").display(),
            staged.display()
        )
    );
    let Some(Value::Float(seconds)) = record.get("seconds") else {
        panic!("the record's seconds are a float");
    };
    assert!(
        *seconds > 0.0 && (seconds * 1000.0).round() / 1000.0 == *seconds,
        "{seconds} is the run's time, rounded to three places"
    );
    let text = bench.file("top/chaos/runs/run-1/run.json");
    assert!(
        text.starts_with("{\n  \"archive\": ") && text.ends_with("\n}\n"),
        "sorted keys, indent 2"
    );
    let mut evidence: Vec<String> = fs::read_dir(bench.at("top/chaos/runs/run-1"))
        .expect("the evidence directory")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    evidence.sort();
    let files = [
        "findings.json",
        "history.jsonl",
        "run.json",
        "suspects.jsonl",
        "sweep-status.json",
    ];
    assert_eq!(evidence, files);
    for row in ["ks-upload", "ks-one"] {
        let receipt = object(&bench.file(&format!("top/chaos/receipts/run-1/{row}.json")));
        let key = json::text(receipt.get("key").expect("the receipt's key"));
        assert!(
            key.contains(r#""outcome":"held""#) && key.contains(r#""run.json":""#),
            "{key}"
        );
    }
    assert!(
        !bench.at("top/chaos/receipts/.run-1.staging").exists(),
        "the staging directory is removed"
    );
    assert_eq!(
        bench
            .file("stand/args.sweep")
            .matches("--set restarts=1")
            .count(),
        1
    );
    assert!(!bench.file("stand/args.listing").contains("SECRET"));
}

#[test]
fn a_run_whose_judge_decides_nothing_is_exit_3_and_a_broken_invariant_is_exit_1() {
    let name = "a_run_whose_judge_decides_nothing_is_exit_3_and_a_broken_invariant_is_exit_1";
    if !alone(module_path!(), name) {
        return;
    }
    let bench = Bench::new();
    bench.receipt("ks-one", "broken", "control", "k9");
    bench.receipt("ks-upload", "held", "control", "k9");
    bench.set("exit.ks-one", "1");
    let (code, out, err) = bench.run(&["--control", "k9"]);
    assert_eq!(err, "");
    assert!(out.ends_with("ks-upload: held\nks-one: broken\n"), "{out}");
    assert_eq!(code, 1);
    assert_eq!(
        json::text(bench.record().get("mode").expect("the mode")),
        r#""control""#
    );
    assert_eq!(
        json::text(bench.record().get("profiles").expect("the profiles")),
        r#"["upload"]"#
    );
}

#[test]
fn a_sweep_that_refuses_its_root_is_recorded_complete_and_judged() {
    let name = "a_sweep_that_refuses_its_root_is_recorded_complete_and_judged";
    if !alone(module_path!(), name) {
        return;
    }
    let bench = Bench::new();
    bench.set("exit.sweep", "2");
    bench.set("act.sweep", "echo 'the root is refused' >&2");
    bench.set("exit.sweep-status", "1");
    bench.receipt("ks-upload", "invalid", "live", "");
    bench.set("exit.ks-upload", "2");
    fs::remove_file(bench.at("stand/receipt.ks-one")).expect("the receipt");
    let (code, out, err) = bench.run(&[]);
    let unkept = "run_scenario: the receipt of ks-one was not kept: cannot read ";
    assert!(
        err.starts_with(unkept) && err.ends_with("ks-one.json: it does not exist\n"),
        "{err}"
    );
    assert!(
        out.ends_with("ks-upload: invalid\nks-one: no receipt: the judge decided nothing\n"),
        "{out}"
    );
    assert_eq!(code, 3);
    let record = bench.record();
    assert_eq!(record.get("complete"), Some(&Value::Bool(true)));
    assert_eq!(json::text(record.get("sweep_exit").expect("the exit")), "2");
    assert_eq!(
        bench.file("top/chaos/runs/run-1/sweep-refusal.txt"),
        "the root is refused\n"
    );
    assert_eq!(
        bench.file("top/chaos/receipts/run-1/ks-one.json"),
        "<absent>"
    );
}

#[test]
fn a_stop_signal_ends_the_sweep_and_stands_in_the_record_and_the_run_is_judged() {
    let name = "a_stop_signal_ends_the_sweep_and_stands_in_the_record_and_the_run_is_judged";
    if !alone(module_path!(), name) {
        return;
    }
    let bench = Bench::new();
    bench.set(
        "act.sweep",
        r#"/usr/bin/mkdir "$3"; kill -TERM "$PPID"; exec /usr/bin/sleep 600"#,
    );
    bench.receipt("ks-upload", "incomplete", "live", "");
    bench.receipt("ks-one", "incomplete", "live", "");
    bench.set("exit.ks-upload", "3");
    bench.set("exit.ks-one", "3");
    let (code, out, err) = bench.run(&[]);
    assert_eq!(err, "run_scenario: stopped by signal 15\n");
    assert!(
        out.ends_with("ks-upload: incomplete\nks-one: incomplete\n"),
        "{out}"
    );
    assert_eq!(code, 3);
    let record = bench.record();
    let shown = |name: &str| json::text(record.get(name).expect("the record's member"));
    assert_eq!(
        (shown("signal"), shown("complete")),
        ("15".to_owned(), "false".to_owned())
    );
    assert_eq!(shown("sweep_exit"), "-15");
    assert_eq!(
        shown("restored"),
        r#"{"archive_verified":false,"cause":null,"left_a_process":0}"#
    );
    let evidence = fs::read_dir(bench.at("top/chaos/runs/run-1"))
        .expect("the evidence")
        .count();
    assert_eq!(evidence, 1, "a stopped run holds run.json alone");
}

#[test]
fn a_fault_in_the_sweep_stands_in_the_record_and_the_run_is_judged() {
    let name = "a_fault_in_the_sweep_stands_in_the_record_and_the_run_is_judged";
    if !alone(module_path!(), name) {
        return;
    }
    let bench = Bench::new();
    bench.set("out.listing", "[]");
    bench.receipt("ks-upload", "incomplete", "live", "");
    bench.receipt("ks-one", "incomplete", "live", "");
    bench.set("exit.ks-upload", "3");
    bench.set("exit.ks-one", "3");
    let seen = || Seen {
        top: bench.at("top"),
        first: None,
        bytes: Vec::new(),
    };
    let (mut out, mut err) = (seen(), seen());
    let [archive, campaign, roots] = bench.paths();
    let mut args = vec!["ks-upload", "run-1", "--archive", &archive];
    args.extend(["--campaign", &campaign, "--roots", &roots]);
    let code = bench.harness_into(&args, &mut out, &mut err);
    let standing = Seen::standing(&bench.at("top"));
    assert_eq!(standing.1, ["ks-one.json", "ks-upload.json"]);
    for (stream, first) in [("output", out.first), ("error", err.first)] {
        assert_eq!(
            first.as_ref(),
            Some(&standing),
            "the first line of standard {stream} follows the last record and the receipts"
        );
    }
    let text = |bytes| String::from_utf8(bytes).expect("the harness writes UTF-8");
    let (out, err) = (text(out.bytes), text(err.bytes));
    assert_eq!(
        out,
        "ks-upload was judged by chaos-judge-validity under the-top\nks-one was judged by \
         chaos-judge-invariant under the-top\nks-upload: incomplete\nks-one: incomplete\n",
        "both judges run behind the fault"
    );
    let early = "run_scenario: the run stopped early: RunError: campaign sim capabilities printed no \
                 capability listing\n";
    assert!(err.starts_with(early), "{err}");
    assert_eq!(code, 3);
    let record = bench.record();
    let error = "RunError: campaign sim capabilities printed no capability listing";
    assert_eq!(record.get("error"), Some(&Value::String(Text::from(error))));
    assert_eq!(record.get("complete"), Some(&Value::Bool(false)));
    let binary = json::text(record.get("campaign_binary").expect("the binary"));
    assert!(binary.contains(r#""sha256_after":null"#), "{binary}");
}

#[test]
fn a_run_under_an_ignored_sigchld_reads_each_exit_as_0_as_the_script_does() {
    let name = "a_run_under_an_ignored_sigchld_reads_each_exit_as_0_as_the_script_does";
    if !alone(module_path!(), name) {
        return;
    }
    let bench = Bench::new();
    bench.set("exit.listing", "7");
    bench.set("exit.confirm", "9");
    bench.set("exit.ks-one", "2");
    // SAFETY: this process runs the case alone, and `SIG_IGN` is a valid disposition.
    let previous = unsafe { libc::signal(libc::SIGCHLD, libc::SIG_IGN) };
    assert_ne!(previous, libc::SIG_ERR);
    let (code, out, err) = bench.run(&[]);
    // SAFETY: as above; the case sets back the disposition it found.
    unsafe { libc::signal(libc::SIGCHLD, previous) };
    assert_eq!(err, "");
    assert_eq!(
        out,
        "ks-upload was judged by chaos-judge-validity under the-top\nks-one was judged by \
         chaos-judge-invariant under the-top\nks-upload: held\nks-one: held\n"
    );
    assert_eq!(code, 0);
    for exit in [
        "listing_exit",
        "sweep_exit",
        "confirm_exit",
        "findings_exit",
    ] {
        assert_eq!(recorded(&bench, exit), "0", "{exit}");
    }
    assert_eq!(recorded(&bench, "complete"), "true");
}

fn recorded(bench: &Bench, name: &str) -> String {
    json::text(bench.record().get(name).expect("the record's member"))
}

#[test]
fn a_binary_that_changed_at_its_path_during_the_run_makes_the_run_incomplete() {
    let name = "a_binary_that_changed_at_its_path_during_the_run_makes_the_run_incomplete";
    if !alone(module_path!(), name) {
        return;
    }
    let bench = Bench::new();
    bench.set("act.findings", r#"echo >> "${HOME%/stand}/campaign""#);
    let binary = sha256(&bench.at("campaign")).expect("the binary's digest");
    bench.run(&[]);
    let changed = sha256(&bench.at("campaign")).expect("the changed binary's digest");
    assert_ne!(binary, changed);
    let after = recorded(&bench, "campaign_binary");
    let digests = format!(
        r#""sha256":"{binary}","sha256_after":"{binary}","source_sha256_after":"{changed}""#
    );
    assert!(after.contains(&digests), "{after}");
    assert_eq!(recorded(&bench, "findings_exit"), "0");
    assert_eq!(recorded(&bench, "complete"), "false");
}

#[test]
fn a_binary_that_left_its_path_records_neither_digest_and_its_fault() {
    let name = "a_binary_that_left_its_path_records_neither_digest_and_its_fault";
    if !alone(module_path!(), name) {
        return;
    }
    let bench = Bench::new();
    bench.set("act.findings", r#"/usr/bin/rm "${HOME%/stand}/campaign""#);
    bench.run(&[]);
    let after = recorded(&bench, "campaign_binary");
    assert!(
        after.contains(r#""sha256_after":null,"source_sha256_after":null"#),
        "{after}"
    );
    let error = recorded(&bench, "error");
    let source = bench.at("campaign");
    assert!(
        error.starts_with("\"RunError: cannot read ") && error.contains(&*source.to_string_lossy()),
        "{error}"
    );
    assert_eq!(recorded(&bench, "complete"), "false");
}

#[test]
fn the_rows_deadline_stops_the_sweep_and_stands_in_the_record() {
    let name = "the_rows_deadline_stops_the_sweep_and_stands_in_the_record";
    if !alone(module_path!(), name) {
        return;
    }
    let bench = Bench::new();
    let ledger = bench.file("top/chaos/ledger.json");
    assert!(ledger.contains(r#""deadline_s": 600"#));
    let ledger = ledger.replace(r#""deadline_s": 600"#, r#""deadline_s": 1"#);
    fs::write(bench.at("top/chaos/ledger.json"), ledger).expect("the ledger");
    bench.set(
        "act.sweep",
        r#"/usr/bin/mkdir "$3"; exec /usr/bin/sleep 600"#,
    );
    let (_, _, err) = bench.run(&[]);
    assert!(
        err.starts_with("run_scenario: the run passed its deadline of 1 s\n"),
        "{err}"
    );
    assert_eq!(recorded(&bench, "deadline_fired"), "true");
    assert_eq!(recorded(&bench, "signal"), "null");
    assert_eq!(recorded(&bench, "sweep_exit"), "-15");
    assert_eq!(recorded(&bench, "complete"), "false");
}

#[test]
fn a_process_in_a_group_the_run_did_not_make_is_added_to_the_restoration_count() {
    let name = "a_process_in_a_group_the_run_did_not_make_is_added_to_the_restoration_count";
    if !alone(module_path!(), name) {
        return;
    }
    let bench = Bench::new();
    let other = r#"/usr/bin/mkdir "$3" "$CAMPAIGN_CGROUP_ROOT/controller"
echo 5 > "$CAMPAIGN_CGROUP_ROOT/controller/cgroup.procs""#;
    bench.set("act.sweep", other);
    let (code, _, err) = bench.run(&[]);
    assert_eq!((code, err.as_str()), (0, ""));
    assert_eq!(
        recorded(&bench, "restored"),
        r#"{"archive_verified":true,"cause":null,"left_a_process":1}"#
    );
    assert_eq!(recorded(&bench, "complete"), "true");
}

#[test]
fn a_stop_behind_the_sweep_leaves_a_run_whose_commands_all_returned_0_incomplete() {
    let name = "a_stop_behind_the_sweep_leaves_a_run_whose_commands_all_returned_0_incomplete";
    if !alone(module_path!(), name) {
        return;
    }
    let bench = Bench::new();
    bench.set(
        "act.findings",
        r#"trap '' TERM; kill -TERM "$PPID"; /usr/bin/sleep 0.5"#,
    );
    let (_, _, err) = bench.run(&[]);
    assert!(
        err.starts_with("run_scenario: stopped by signal 15\n"),
        "{err}"
    );
    assert_eq!(recorded(&bench, "findings_exit"), "0");
    assert_eq!(recorded(&bench, "signal"), "15");
    assert_eq!(recorded(&bench, "complete"), "false");
}

#[test]
fn the_cgroup_root_option_stands_ahead_of_the_variable() {
    let name = "the_cgroup_root_option_stands_ahead_of_the_variable";
    if !alone(module_path!(), name) {
        return;
    }
    let mut bench = Bench::new();
    bench.variable = "stand";
    let cgroup = bench.at("cgroup");
    let cgroup = cgroup.to_str().expect("a UTF-8 path");
    let (code, _, err) = bench.run(&["--cgroup-root", cgroup]);
    assert_eq!((code, err.as_str()), (0, ""));
    assert_eq!(recorded(&bench, "cgroup_root"), format!(r#""{cgroup}""#));
    assert_eq!(
        bench.file("stand/environ.sweep"),
        format!("unset|{cgroup}\n"),
        "the command gets the option's root"
    );
}
