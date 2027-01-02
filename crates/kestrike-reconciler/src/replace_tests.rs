//! Whole orders over real files with a service manager of the case's own ([`Host`]), each cut at every step. A cut
//! ends the order as a kill of the process does: nothing of it runs behind the cut. The `verdict` of a build is the
//! case's own as well, and the wait for the clock asks no clock here.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::{Path, PathBuf};

use kestrike_aws::sha256_hex;
use serde_json::{Value, json};

use super::{Acting, Begin, End, Order, made, replace};
use crate::attempt::{Act, Head, Record, Ruling};
use crate::fixture::Scratch;
use crate::state::tests::Unforked;

#[path = "replace_histories_tests.rs"]
mod histories;

/// The holds of a unit that no restore and no takeover ever stopped.
const HOLDS: &str = "holds kestrike-reconciler v1\n";

/// A build, as a case writes one: a text that names the one format of the configuration it reads.
const OLD: &str = "a build that reads format 1\n";
const NEW: &str = "a build that reads format 2\n";

/// The point of an order at which a case ends it, as a kill of the process would: nothing of the order runs behind
/// it. `Ahead` and `Behind` stand on the two sides of an act or of a line of the record. `Fails` lets a line's write
/// fail with nothing written, and `Torn` with half of it written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cut {
    Ahead,
    Behind,
    Fails,
    Torn,
}

/// What a cut ends an order with, in the place of its [`End`].
struct Killed;

/// The unit as the service manager holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Unit {
    state: &'static str,
    /// The count of runs so far, which the `InvocationID` of the last one spells. No run has none.
    run: u32,
    job: &'static str,
    /// The text of the unit file at the last `daemon-reload`.
    loaded: String,
}

impl Unit {
    fn invocation(&self) -> String {
        match self.run {
            0 => String::new(),
            run => format!("{run:032x}"),
        }
    }
}

type Hook = fn(&mut Host);

/// A host with a service manager of the case's own over real files.
struct Host {
    tree: PathBuf,
    unit: Unit,
    /// The words given to the service manager, `show` apart, and each step of the order, in their order.
    steps: Vec<String>,
    cut: Option<(usize, Cut)>,
    /// What a case does to the host ahead of the step of that name.
    ahead: Option<(&'static str, Hook)>,
    verdict: i32,
    settles: bool,
    fails: Option<Act>,
    /// What a case makes of the service manager's reply on the unit.
    reply: Option<fn(String) -> Result<String, String>>,
    /// The lines that the order showed a person.
    told: Vec<String>,
}

impl Host {
    fn path(&self, name: &str) -> PathBuf {
        self.tree.join(name)
    }

    /// Ends the order where the case cuts it, and notes the step.
    fn step(&mut self, name: String, side: Cut) {
        if side == Cut::Ahead {
            if let Some((_, change)) = self.ahead.take_if(|(at, _)| *at == name) {
                change(self);
            }
            self.steps.push(name);
        }
        if self.cut == Some((self.steps.len(), side)) {
            resume_unwind(Box::new(Killed));
        }
    }

    /// Starts what stands at the unit's path: a run that stays where the build reads the configuration's format,
    /// and one that ends at once with a failing status where it does not.
    fn start(&mut self) {
        let config: Value =
            serde_json::from_slice(&fs::read(self.path("config.json")).unwrap()).unwrap();
        let build = fs::read_to_string(self.path("build")).unwrap();
        let reads = build.contains(&format!("reads format {}", config["format"]));
        self.unit.run += 1;
        self.unit.state = if reads { "active" } else { "failed" };
    }
}

impl Acting for Host {
    fn manager(&mut self, words: &[&str]) -> Result<String, String> {
        match words {
            ["show", ..] => {
                let Unit {
                    state, job, loaded, ..
                } = &self.unit;
                let line = |name: &str| {
                    let line = loaded.lines().find_map(|line| line.strip_prefix(name));
                    line.unwrap_or("infinity").to_owned()
                };
                let command = line("ExecStart=");
                let program = command.split(' ').next().unwrap();
                let (limit, unit) = (line("LimitCORE="), self.path("unit"));
                let reply = format!(
                    "ExecStart={{ path={program} ; argv[]={command} ; ignore_errors=no ; start_time=[n/a] }}\n\
                     LimitCORE={limit}\nLimitCORESoft={limit}\nActiveState={state}\nFragmentPath={}\nUnitFileState=enabled\nJob={job}\n\
                     InvocationID={}\n",
                    unit.display(),
                    self.unit.invocation()
                );
                self.reply.map_or(Ok(reply.clone()), |change| change(reply))
            }
            ["stop", "kestrike-reconciler"] => {
                self.unit.state = "inactive";
                Ok(String::new())
            }
            ["start", "kestrike-reconciler"] => {
                self.start();
                Ok(String::new())
            }
            ["daemon-reload"] => {
                self.unit.loaded = fs::read_to_string(self.path("unit")).unwrap();
                Ok(String::new())
            }
            words => panic!("the service manager takes no {words:?}"),
        }
    }

    fn service(&self) -> (u32, u32) {
        let own = fs::metadata(&self.tree).unwrap();
        (own.uid(), own.gid())
    }

    fn verdict(&mut self, build: &Path, config: &Path, outputs: [File; 2]) -> Result<i32, String> {
        use std::io::Write;
        let read: Value = serde_json::from_slice(&fs::read(config).unwrap()).unwrap();
        let reads = format!("reads format {}", read["format"]);
        for mut output in outputs {
            writeln!(output, "zone zz-fixture-1a, table kestrike-store").unwrap();
        }
        self.steps.push(format!("verdict of {}", build.display()));
        match fs::read_to_string(build).unwrap().contains(&reads) {
            true => Ok(self.verdict),
            false => Ok(2),
        }
    }

    fn append(&mut self, record: &mut File, text: &str) -> io::Result<()> {
        use std::io::Write;
        let last = text.trim_end().lines().next_back().unwrap();
        let name = last.rsplit_once(' ').unwrap().0.to_owned();
        self.step(name, Cut::Ahead);
        for (kind, length) in [(Cut::Fails, 0), (Cut::Torn, text.len() / 2)] {
            if self.cut == Some((self.steps.len(), kind)) {
                record.write_all(&text.as_bytes()[..length]).unwrap();
                return Err(io::Error::from_raw_os_error(libc::ENOSPC));
            }
        }
        record.write_all(text.as_bytes())?;
        self.step(String::new(), Cut::Behind);
        Ok(())
    }

    fn tell(&mut self, line: &str) {
        self.told.push(line.to_owned());
    }

    fn act(&mut self, act: Act, attempt: &Path, head: &Head) -> Result<(), String> {
        let record = fs::read_to_string(attempt.join("record")).unwrap();
        let begun = format!("begun {act:?} ").to_lowercase();
        let last = record.lines().next_back().unwrap();
        assert!(last.starts_with(&begun), "{act:?} stands behind `{last}`");
        self.step(format!("{act:?}").to_lowercase(), Cut::Ahead);
        if self.fails == Some(act) {
            return Err("planted".to_owned());
        }
        made(self, act, attempt, head)?;
        self.step(String::new(), Cut::Behind);
        Ok(())
    }

    fn settled(&mut self, changed: i64) -> bool {
        assert_eq!(
            changed,
            fs::metadata(self.path("config.json")).unwrap().ctime()
        );
        self.settles
    }
}

fn unit_file(tree: &Path, name: &str) -> String {
    let tree = tree.display();
    format!(
        "[Service]\n# {name}\nExecStart={tree}/build run --config {tree}/config.json\nRestart=always\nLimitCORE=1\n"
    )
}

/// The configuration that the old build reads and the one that the order makes of it.
fn config(format: u32) -> Value {
    let mut config = json!({
        "format": format, "state": "/state", "zone": 1, "name": "zz-fixture-1a", "population_cap": 40
    });
    if format == 1 {
        config["replacement"] = json!({"size_gib": 7, "kind": "secret-kind"});
    }
    config
}

fn sha256(path: &Path) -> String {
    sha256_hex(&fs::read(path).unwrap())
}

/// The order of one direction over the files of `tree`, or its `resume`.
fn order(tree: &Path, way_back: bool, begins: bool) -> Order {
    let begin = Begin {
        build: tree.join("next-build"),
        sha256: sha256_hex(if way_back { OLD } else { NEW }.as_bytes()),
        unit: tree.join("next-unit"),
        outgoing: sha256_hex(if way_back { NEW } else { OLD }.as_bytes()),
        former: way_back.then(|| tree.join("former.json")),
        differs: BTreeSet::new(),
        tries: false,
    };
    Order {
        attempt: tree.join("attempt"),
        lock: tree.join("holds"),
        ruled_out: None,
        no_hold: Some(sha256_hex(HOLDS.as_bytes())),
        begin: begins.then_some(begin),
    }
}

/// One direction of the order over a tree of its own, with the unit running on the outgoing files.
struct Site {
    scratch: Scratch,
    way_back: bool,
    host: RefCell<Host>,
}

impl Site {
    fn new(name: &str, way_back: bool) -> Self {
        let scratch = Scratch::new(name);
        let tree = scratch.path().to_owned();
        let (was, next) = if way_back { (2, 1) } else { (1, 2) };
        let build = |format| if format == 1 { OLD } else { NEW };
        let put = |name: &str, text: &str, mode| {
            let path = scratch.write(name, text);
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        };
        put("build", build(was), 0o755);
        put("config.json", &config(was).to_string(), 0o644);
        put(
            "unit",
            &unit_file(&tree, "the unit file that stands"),
            0o644,
        );
        put("next-build", build(next), 0o755);
        put(
            "next-unit",
            &unit_file(&tree, "the unit file that comes in"),
            0o644,
        );
        put("former.json", &config(1).to_string(), 0o600);
        put("holds", HOLDS, 0o600);
        let unit = Unit {
            state: "active",
            run: 1,
            job: "",
            loaded: unit_file(&tree, "the unit file that stands"),
        };
        let host = RefCell::new(Host {
            tree,
            unit,
            steps: Vec::new(),
            cut: None,
            ahead: None,
            verdict: 5,
            settles: true,
            fails: None,
            reply: None,
            told: Vec::new(),
        });
        Self {
            scratch,
            way_back,
            host,
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.scratch.path().join(name)
    }

    fn order(&self, begins: bool) -> Order {
        order(self.scratch.path(), self.way_back, begins)
    }

    /// Runs `order`, or returns none where the case cut it.
    fn call(&self, order: &Order) -> Option<End> {
        let _unforked = Unforked::new();
        let mut host = self.host.borrow_mut();
        let ended = catch_unwind(AssertUnwindSafe(|| replace(order, &mut *host)));
        host.cut = None;
        match ended {
            Ok(end) => Some(end),
            Err(killed) if killed.is::<Killed>() => None,
            Err(panic) => resume_unwind(panic),
        }
    }

    fn begin(&self) -> End {
        self.call(&self.order(true)).unwrap()
    }

    fn resume(&self) -> End {
        self.call(&self.order(false)).unwrap()
    }

    /// Lets the next order end at the step `name` of [`STEPS`], on that side of it. The `verdict` is the step ahead
    /// of them.
    fn cuts(&self, name: &str, side: Cut) {
        let at = STEPS.iter().position(|step| *step == name);
        let at = at.unwrap_or_else(|| panic!("the order has no step {name}"));
        self.host.borrow_mut().cut = Some((at + 2, side));
    }

    /// Begins the order and kills it at the step `name`, on that side of it.
    fn cut(&self, name: &str, side: Cut) {
        self.cuts(name, side);
        let ended = self.call(&self.order(true));
        assert!(ended.is_none(), "{name}: {ended:?}");
    }

    /// What a unit reads and how the unit stands: what an order that changes nothing leaves.
    fn standing(&self) -> ([String; 3], Unit) {
        let files = ["build", "config.json", "unit"].map(|name| {
            let meta = fs::metadata(self.path(name)).unwrap();
            format!(
                "{} {:o} {}",
                sha256(&self.path(name)),
                meta.mode(),
                meta.ino()
            )
        });
        (files, self.host.borrow().unit.clone())
    }

    /// The format of the configuration, the text of the executable and the second line of the unit file.
    fn pair(&self) -> (Value, String, String) {
        let config: Value =
            serde_json::from_slice(&fs::read(self.path("config.json")).unwrap()).unwrap();
        let unit = fs::read_to_string(self.path("unit")).unwrap();
        let build = fs::read_to_string(self.path("build")).unwrap();
        (config, build, unit.lines().nth(1).unwrap().to_owned())
    }

    fn assert_incoming_runs(&self, what: &str) {
        let (expected, build) = if self.way_back { (1, OLD) } else { (2, NEW) };
        let unit = "# the unit file that comes in".to_owned();
        assert_eq!(
            self.pair(),
            (config(expected), build.to_owned(), unit),
            "{what}"
        );
        let unit = self.host.borrow().unit.clone();
        assert_eq!((unit.state, unit.run), ("active", 2), "{what}");
        for (name, mode) in [("build", 0o755), ("config.json", 0o644), ("unit", 0o644)] {
            let meta = fs::metadata(self.path(name)).unwrap();
            assert_eq!(meta.mode() & 0o7777, mode, "{what}: {name}");
        }
    }

    fn record(&self) -> Option<Record> {
        Record::read(&fs::read(self.path("attempt/record")).unwrap())
    }

    fn rules_out(&self, text: &str) -> Order {
        let ruling = Ruling {
            sha256: sha256_hex(text.as_bytes()),
            by: "entry 7".to_owned(),
        };
        Order {
            ruled_out: Some(ruling),
            ..self.order(false)
        }
    }
}

/// The order's steps behind its `verdict`, by hand: the head, and for each of the six acts its two lines around it.
const STEPS: [&str; 19] = [
    "head",
    "begun stop",
    "stop",
    "ended stop",
    "begun rename",
    "rename",
    "ended rename",
    "begun install",
    "install",
    "ended install",
    "begun unit",
    "unit",
    "ended unit",
    "begun reload",
    "reload",
    "ended reload",
    "begun start",
    "start",
    "ended start",
];

/// RECORD-FIRST and READ-THEN-ACT, at every cut. In both directions, over a unit that runs and over one that was
/// down, an order is killed ahead of each of its 19 steps and behind it, and one call of `resume` follows. By hand:
/// no record stands ahead of the head, and behind `begun start` with no run seen that start may have been made, so
/// those three cuts of the 38 change nothing and name the escalation owner. Every other cut ends with the incoming
/// pair running since one start.
#[test]
fn a_resume_from_each_cut_ends_with_the_right_pair_running_or_changes_nothing_and_names_the_owner()
{
    let (mut cuts, mut nothing) = (0, 0);
    for way_back in [false, true] {
        for state in ["active", "inactive"] {
            for step in STEPS {
                for side in [Cut::Ahead, Cut::Behind] {
                    let what = format!("{side:?} {step}, way back {way_back}, {state}");
                    let site = Site::new("replace-cut", way_back);
                    site.host.borrow_mut().unit.state = state;
                    site.cut(step, side);
                    let before = site.standing();
                    let end = site.resume();
                    cuts += 1;
                    match (step, side) {
                        ("head" | "start", Cut::Ahead) | ("begun start", Cut::Behind) => {
                            assert_eq!(end.code, 14, "{what}: {}", end.text);
                            assert!(end.text.contains("escalation owner"), "{}", end.text);
                            assert_eq!(site.standing(), before, "{what}");
                            nothing += 1;
                        }
                        _ => {
                            assert_eq!(end.code, 0, "{what}: {}", end.text);
                            site.assert_incoming_runs(&what);
                            assert_eq!(site.resume().code, 0, "{what}: resumed again");
                            site.assert_incoming_runs(&what);
                        }
                    }
                }
            }
        }
    }
    assert_eq!((cuts, nothing), (152, 12));
}

/// RECORD-FIRST at each failed write: each of the 13 lines of the record fails once with nothing written and once
/// with half of it written, in both directions. The order ends there at status 12, or at 2 for the head, with no step
/// behind the line. `resume` over a record that ends with a whole line goes on, and over one that was torn, or that
/// holds no head, it changes nothing.
#[test]
fn a_line_that_is_not_written_ends_the_order_ahead_of_its_act_and_a_torn_one_lets_nothing_act() {
    let mut writes = 0;
    for way_back in [false, true] {
        for step in STEPS
            .into_iter()
            .filter(|step| step.contains(' ') || *step == "head")
        {
            for kind in [Cut::Fails, Cut::Torn] {
                let what = format!("{kind:?} {step}, way back {way_back}");
                let site = Site::new("replace-write", way_back);
                site.cuts(step, kind);
                let end = site.begin();
                let expected = if step == "head" { 2 } else { 12 };
                assert_eq!(end.code, expected, "{what}: {}", end.text);
                assert_eq!(site.host.borrow().steps.last().unwrap(), step, "{what}");
                let before = site.standing();
                let end = site.resume();
                match kind == Cut::Fails && step != "head" {
                    true => {
                        assert_eq!(end.code, 0, "{what}: {}", end.text);
                        site.assert_incoming_runs(&what);
                    }
                    false => {
                        assert_eq!(end.code, 14, "{what}: {}", end.text);
                        assert_eq!(site.standing(), before, "{what}");
                    }
                }
                writes += 1;
            }
        }
    }
    assert_eq!(writes, 52);
}

/// A stopped order whose own executable was damaged starts the outgoing build again, and that start is cut ahead of
/// each of its three steps and behind it. A start that may have been made is made no second time.
#[test]
fn the_start_of_the_outgoing_build_is_cut_at_each_step_and_made_once() {
    let rows = [
        ("begun restart", Cut::Ahead, 13),
        ("begun restart", Cut::Behind, 14),
        ("restart", Cut::Ahead, 14),
        ("restart", Cut::Behind, 13),
        ("ended restart", Cut::Ahead, 13),
        ("ended restart", Cut::Behind, 13),
    ];
    for way_back in [false, true] {
        for (step, side, code) in rows {
            let site = Site::new("replace-restart", way_back);
            site.cut("ended stop", Cut::Behind);
            fs::write(site.path("attempt/build"), "damaged").unwrap();
            let (files, _) = site.standing();
            let steps = site.host.borrow().steps.len();
            let at = ["begun restart", "restart", "ended restart"];
            let at = steps + 1 + at.iter().position(|name| *name == step).unwrap();
            site.host.borrow_mut().cut = Some((at, side));
            assert!(site.call(&site.order(false)).is_none(), "{step}");
            let end = site.resume();
            assert_eq!(end.code, code, "{side:?} {step}: {}", end.text);
            let (now, unit) = site.standing();
            assert_eq!(now, files, "{side:?} {step}");
            let expected = if code == 13 {
                ("active", 2)
            } else {
                ("inactive", 1)
            };
            assert_eq!((unit.state, unit.run), expected, "{side:?} {step}");
        }
    }
}

/// The road by which a person gives an attempt up ahead of the rename: a `resume` that rules the incoming build out.
/// From `begun stop` with the unit still up it makes no act. With the unit stopped, behind `begun stop` and behind
/// `ended stop`, it starts the outgoing build again. The ruling stands in the record, so a later `resume` that names
/// none installs nothing either. Behind the rename the same ruling changes nothing.
#[test]
fn a_resume_that_rules_the_incoming_build_out_ahead_of_the_rename_leaves_the_outgoing_one_running()
{
    for way_back in [false, true] {
        let incoming = if way_back { OLD } else { NEW };
        let roads = [("begun stop", 1), ("stop", 2), ("ended stop", 2)];
        for (step, runs) in roads {
            let site = Site::new("replace-given-up", way_back);
            let (files, _) = site.standing();
            site.cut(step, Cut::Behind);
            let end = site.call(&site.rules_out(incoming)).unwrap();
            assert_eq!(end.code, 13, "{step}: {}", end.text);
            for _ in 0..2 {
                let (now, unit) = site.standing();
                assert_eq!(
                    (now, unit.state, unit.run),
                    (files.clone(), "active", runs),
                    "{step}"
                );
                assert_eq!(site.resume().code, 13, "{step}");
            }
            let ruling = Ruling {
                sha256: sha256_hex(incoming.as_bytes()),
                by: "entry 7".to_owned(),
            };
            assert_eq!(site.record().unwrap().rulings, [ruling], "{step}");
        }
        let site = Site::new("replace-given-up-late", way_back);
        site.cut("ended rename", Cut::Behind);
        let before = site.standing();
        assert_eq!(site.call(&site.rules_out(incoming)).unwrap().code, 14);
        assert_eq!(site.standing(), before);
    }
}

/// What a case's history leaves: the outcome of one `resume`, which changes nothing and names the owner.
fn assert_nothing(site: &Site, what: &str) -> String {
    let before = site.standing();
    let end = site.resume();
    assert_eq!(end.code, 14, "{what}: {}", end.text);
    assert!(
        end.text.contains("start and install nothing further"),
        "{what}: {}",
        end.text
    );
    assert_eq!(site.standing(), before, "{what}");
    end.text
}

/// An uncut order makes its steps in the order of [`STEPS`], behind the `verdict` of the attempt's own copy, and
/// shows a person each act behind the line that it follows.
#[test]
fn an_uncut_order_makes_its_acts_in_order_from_the_attempt_s_own_copies() {
    for way_back in [false, true] {
        let site = Site::new("replace-whole", way_back);
        let end = site.begin();
        assert_eq!(end.code, 0, "{}", end.text);
        site.assert_incoming_runs("uncut");
        let host = site.host.borrow();
        let verdict = format!("verdict of {}", site.path("attempt/build").display());
        assert_eq!(host.steps[0], verdict);
        assert_eq!(host.steps[1..], STEPS);
        let told = ["stop", "rename", "install", "unit", "reload", "start"];
        assert_eq!(host.told[0], "verdict 5");
        assert_eq!(host.told[1], "behind `head`: stop");
        for (line, pair) in host.told[2..].iter().zip(told.windows(2)) {
            let (ahead, next) = (
                format!("behind `ended {} ", pair[0]),
                format!("`: {}", pair[1]),
            );
            assert!(line.starts_with(&ahead) && line.ends_with(&next), "{line}");
        }
        assert_eq!(host.told.len(), 7);
    }
}

/// A start that was made and not seen: the service manager took the start, the shell was lost and the run ended by
/// itself. The record ends at `begun start`, so no second start follows.
#[test]
fn a_start_that_was_made_and_not_seen_is_made_no_second_time() {
    for way_back in [false, true] {
        for state in ["failed", "inactive", "activating", "deactivating"] {
            let site = Site::new("replace-unseen", way_back);
            site.cut("start", Cut::Behind);
            site.host.borrow_mut().unit.state = state;
            let text = assert_nothing(&site, state);
            assert!(text.contains("the start may have been made"), "{text}");
            assert_eq!(site.host.borrow().unit.run, 2, "{state}");
        }
    }
}

/// A later install by somebody else: behind a cut a third build stands at the unit's path, and it stays there.
#[test]
fn a_later_install_by_somebody_else_stays_at_the_unit_s_path() {
    for way_back in [false, true] {
        for step in [
            "stop",
            "ended stop",
            "ended rename",
            "install",
            "ended install",
            "ended reload",
        ] {
            let site = Site::new("replace-later", way_back);
            site.cut(step, Cut::Behind);
            fs::write(site.path("build"), "a third build\n").unwrap();
            let text = assert_nothing(&site, step);
            assert!(text.contains("executable other"), "{text}");
        }
    }
}

/// The source between its read and its copy: a publisher changes what the source's name holds. Ahead of the copy the
/// order ends at the digest of what it copied, with no `verdict` run of it. Behind the copy the order goes on from
/// the attempt's own file.
#[test]
fn a_source_that_changes_ahead_of_its_copy_is_not_run_and_behind_it_is_not_read() {
    let site = Site::new("replace-source", false);
    fs::write(
        site.path("next-build"),
        "another build that reads format 2\n",
    )
    .unwrap();
    let before = site.standing();
    let end = site.begin();
    assert_eq!(end.code, 7, "{}", end.text);
    let read = sha256(&site.path("next-build"));
    assert!(end.text.contains(&format!(
        "SHA-256 {read}, not {}",
        sha256_hex(NEW.as_bytes())
    )));
    assert_eq!(
        site.host.borrow().steps,
        Vec::<String>::new(),
        "no `verdict` ran"
    );
    assert_eq!(site.standing(), before);
    let site = Site::new("replace-source-later", false);
    site.cut("ended stop", Cut::Behind);
    fs::write(
        site.path("next-build"),
        "another build that reads format 2\n",
    )
    .unwrap();
    assert_eq!(site.resume().code, 0);
    site.assert_incoming_runs("from its own copy");
}

/// Two ways of reading the format, and what a read prints: one reader takes the number of a whole file alone, in the
/// preparation and behind a cut, and shows every other file as `unknown`. A format that is a text, one behind which
/// the file is broken, one that stands twice, a second document and a text that is no format end the preparation,
/// and none of them, nor a value beside them, stands in what the order prints.
#[test]
fn one_reader_takes_a_whole_file_s_format_and_shows_no_other_value_of_it() {
    for text in [
        r#"{"format": "1", "table": "secret"}"#,
        r#"{"format": 1, "table": "secret""#,
        r#"{"format": 1, "format": 1, "table": "secret"}"#,
        r#"{"format": 1} {"table": "secret"}"#,
        r#"{"format": "secret"}"#,
        r#"{"format": 3141592653}"#,
        r#"{"table": "secret"}"#,
    ] {
        let site = Site::new("replace-format", false);
        fs::write(site.path("config.json"), text).unwrap();
        let before = site.standing();
        let end = site.begin();
        assert_eq!(end.code, 2, "{text}: {}", end.text);
        assert!(
            end.text.contains("it states format unknown, expected 1"),
            "{}",
            end.text
        );
        assert_eq!(site.standing(), before, "{text}");
        let cut = Site::new("replace-format-cut", false);
        cut.cut("ended rename", Cut::Behind);
        fs::write(cut.path("config.json"), text).unwrap();
        let shown = assert_nothing(&cut, text);
        assert!(
            shown.contains("configuration other of format unknown"),
            "{shown}"
        );
        for printed in [end.text, shown, cut.host.borrow().told.concat()] {
            assert!(
                !printed.contains("secret") && !printed.contains("3141592653"),
                "{printed}"
            );
        }
    }
}
