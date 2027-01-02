//! Each sweep runs in a scratch directory of its own with the test executable as its roles: the
//! case `a_role_stands_in` plays the plan the directory `stand` holds for its profile and role.
//!
//! The hardware lane script produced the rows in `sweep_recorded.json` at the commit and the blobs
//! named in the fixture's head. The head's `in_source` member names each expected value the cases
//! state themselves. When replay behavior intentionally differs from a recorded script rule,
//! maintainers remove the rows governed by that rule, identify each removed row and the reason for
//! removal, and set `Family.rows` to the remaining row count.

use super::*;
use crate::hardware_host::Kernel;
use crate::hardware_run::case::tests::{Bench, profile, run};
use crate::hardware_run::ending::tests::{
    Faults, Finished, RUNNING, Road, UNACKNOWLEDGED, ended_role, refused_proof, removal,
    survivor_refused, unread_at_the_close, unstopped, unwritten_at_a_clean_close,
};
use crate::hardware_run::recorded::{Family, MANIFEST, SCRIPTS, admitted};
use crate::paths::tests::Scratch;
use crate::restart::{rerun, started_again};
use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, Instant, UNIX_EPOCH};

const DATA: &str = include_str!("sweep_recorded.json");
const ROLE: &str = "hardware_run::sweep::tests::a_role_stands_in";
const BOOT: &str = "01234567-89ab-cdef-0123-456789abcdef";
const LIMIT: Duration = Duration::from_secs(60);
const TOKEN: &str = "KESTRIKE_TOOLS_SWEEP_SIGNALLED";
const ROOT: &str = "KESTRIKE_TOOLS_SWEEP_ROOT";

/// The families of the recorded document with the pinned count of rows and the recorded outputs
/// of each. A `supported` row is one edit, and a `seconds` row one role with its sum.
const FAMILIES: [Family; 4] = [
    Family {
        name: "supported",
        rows: 21,
        outputs: &["path", "value"],
    },
    Family {
        name: "sweeps",
        rows: 31,
        outputs: &["result", "started", "reserved", "markers", "again"],
    },
    Family {
        name: "kills",
        rows: 26,
        outputs: &["output", "receipt", "sent"],
    },
    Family {
        name: "seconds",
        rows: 35,
        outputs: &["profile", "role", "seconds"],
    },
];

/// The recorded document, admitted against the three scripts and the manifest its recorder read.
fn data() -> Value {
    let blobs = [SCRIPTS[0], SCRIPTS[1], SCRIPTS[2], MANIFEST];
    match admitted(DATA, "source", &blobs, &FAMILIES) {
        Ok(document) => Value::Object(document),
        Err(refusal) => panic!("sweep_recorded.json: {refusal}"),
    }
}

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}
fn parsed(text: &str) -> Value {
    json::parse(text).unwrap()
}
fn field<'a>(value: &'a Value, key: &str) -> &'a Value {
    object(value).get(key).unwrap()
}
fn list(value: &Value) -> &[Value] {
    let Value::Array(items) = value else {
        panic!("expected an array")
    };
    items
}
fn string(value: &Value) -> &str {
    let Value::String(text) = value else {
        panic!("expected a text")
    };
    text.to_str().unwrap()
}
fn number(value: &Value) -> i32 {
    json::text(value).parse().unwrap()
}
fn words(args: &[&str]) -> Vec<OsString> {
    args.iter().map(OsString::from).collect()
}
fn dotted(label: &str) -> String {
    label.replace('/', ".")
}
fn rows(names: &[&str]) -> Vec<Value> {
    let data = data();
    let found: Vec<Value> = list(field(&data, "sweeps"))
        .iter()
        .filter(|row| names.contains(&string(field(row, "name"))))
        .cloned()
        .collect();
    assert_eq!(found.len(), names.len(), "each named row is recorded once");
    found
}

/// Applies one recorded edit to an object of `manifest`: a path with a JSON text sets the member,
/// and a path alone removes it.
fn edit(manifest: &mut Value, edit: &Value) {
    let (key, parents) = list(&list(edit)[0]).split_last().unwrap();
    let mut at = manifest;
    for parent in parents {
        let Value::Object(holder) = at else {
            panic!("the path leaves the objects")
        };
        at = holder.get_mut(string(parent)).unwrap();
    }
    let Value::Object(holder) = at else {
        panic!("the path leaves the objects")
    };
    match list(edit).get(1) {
        Some(value) => holder.insert(string(key), parsed(string(value))),
        None => drop(holder.remove(string(key)).unwrap()),
    }
}

/// When `row` contains `keep`, `manifest` retains only the listed profiles from the committed
/// manifest. `manifest` applies the recorded `supported` edits if `row` contains that key, then
/// applies the row's own edits.
fn manifest(row: &Value) -> Value {
    let data = data();
    let mut manifest = parsed(&fs::read_to_string(hl::manifest_path(&top())).unwrap());
    if let Some(keep) = object(row).get("keep") {
        let Value::Object(top) = &mut manifest else {
            panic!("the manifest is an object")
        };
        let Some(Value::Object(profiles)) = top.remove("profiles") else {
            panic!("the manifest holds profiles")
        };
        let mut kept = Object::new();
        for (name, profile) in profiles.into_members() {
            if list(keep).iter().any(|keep| name == string(keep)) {
                kept.insert(name, profile);
            }
        }
        top.insert("profiles", Value::Object(kept));
    }
    let supported = object(row).get("supported").is_some();
    let shared = if supported {
        list(field(&data, "supported"))
    } else {
        &[]
    };
    let own = object(row).get("edits").map_or(&[][..], list);
    for change in shared.iter().chain(own) {
        edit(&mut manifest, change);
    }
    manifest
}

/// `TOLD` records the first SIGTERM or SIGINT the stand-in receives.
static TOLD: Interrupt = Interrupt::new();

fn awaited(path: &Path) {
    let begun = Instant::now();
    while !path.exists() && begun.elapsed() < LIMIT {
        thread::sleep(Duration::from_millis(5));
    }
}

/// The stand-in follows `<stand>/<profile>.<role>.plan` and writes its arguments to `.argv` and,
/// to `.lock`, the count of its descriptors that name `fis.lock` of its custody directory. With
/// `term` it records SIGTERM and SIGINT, writes `.ready`, and later writes the line `signal <n>`
/// for the first recorded signal, or `signal none` if the wait ends without a recorded signal. It
/// waits for the `.ready` file of each role in `awaits` and the `.reported` file of each role in
/// `after`. With `lane` it then runs a case of the lane over its custody directory and ends as
/// [`lane_role`] says. With `receipt` it writes that text to `.receipt` and names the file on standard
/// error. It writes `says` to standard output, with `leaves` it leaves a file in its custody
/// directory as [`leave`] says, then raises `dies` if present. If execution
/// continues, the role exits with `exit`, defaulting to 0.
fn stand_in(stand: &Path, role: &[OsString]) -> ! {
    let named = |at: usize| role[at].to_str().expect("a role's name is UTF-8");
    let label = format!("{}.{}", named(1), named(3));
    let at = |suffix: &str| stand.join(format!("{label}{suffix}"));
    let plan = parsed(&fs::read_to_string(at(".plan")).expect("the role has a plan"));
    let plan = object(&plan);
    let argv = role.iter().map(|word| Value::String(Text::from_os(word)));
    fs::write(at(".argv"), json::text(&Value::Array(argv.collect()))).unwrap();
    let custody = role.iter().position(|word| word == "--custody").unwrap();
    let lock = Path::new(&role[custody + 1]).join("fis.lock");
    let open = fs::read_dir("/proc/self/fd").unwrap();
    let held = open.filter(|entry| {
        fs::read_link(entry.as_ref().unwrap().path()).is_ok_and(|target| target == lock)
    });
    fs::write(at(".lock"), held.count().to_string()).unwrap();
    let term = plan.get("term").is_some();
    if term {
        for signal in [libc::SIGTERM, libc::SIGINT] {
            // SAFETY: the action calls `Interrupt::record` alone, which is async-signal-safe.
            unsafe { signal_hook::low_level::register(signal, move || TOLD.record(signal)) }
                .unwrap();
        }
        fs::write(at(".ready"), "").unwrap();
    }
    for (key, suffix) in [("awaits", ".ready"), ("after", ".reported")] {
        for other in plan.get(key).map_or(&[][..], list) {
            awaited(&stand.join(dotted(string(other)) + suffix));
        }
    }
    if let Some(how) = plan.get("lane") {
        lane_role(Path::new(&role[custody + 1]), string(how));
    }
    let mut out = io::stdout();
    if term {
        let begun = Instant::now();
        while TOLD.recorded().is_none() && begun.elapsed() < LIMIT {
            thread::sleep(Duration::from_millis(5));
        }
        let took = TOLD
            .recorded()
            .map_or("none".to_owned(), |signal| signal.to_string());
        writeln!(out, "signal {took}").unwrap();
        out.flush().unwrap();
    }
    if let Some(receipt) = plan.get("receipt") {
        fs::write(at(".receipt"), string(receipt)).unwrap();
        eprintln!("receipt: {}", at(".receipt").display());
    }
    let says = plan.get("says").map_or("", string);
    out.write_all(says.as_bytes()).unwrap();
    out.flush().unwrap();
    if let Some(left) = plan.get("leaves") {
        leave(
            Path::new(&role[custody + 1]),
            named(1),
            named(3),
            string(left),
        );
    }
    if let Some(signal) = plan.get("dies") {
        fs::write(at(".pid"), std::process::id().to_string()).unwrap();
        // SAFETY: `raise` takes one integer and sends the signal to the calling thread alone.
        unsafe { libc::raise(number(signal)) };
    }
    std::process::exit(plan.get("exit").map_or(0, number));
}

/// The sweep passes the stand-in directory after `--`, followed by the role's own words, which
/// begin with `--profile`. A run with other words passes at once.
#[test]
fn a_role_stands_in() {
    let words: Vec<OsString> = std::env::args_os().collect();
    let behind = words.iter().position(|word| word == "--");
    if let Some([stand, role @ ..]) = behind.map(|at| &words[at + 1..])
        && role.first().is_some_and(|word| word == "--profile")
    {
        stand_in(Path::new(stand), role);
    }
}

/// `Heard` retains successful writes. When a write starts with `- <label> (episode `, `Heard`
/// creates or truncates `stand/<dotted label>.reported`. `fails_at` selects the `write` call that
/// returns `EPIPE`, counting calls from 0.
struct Heard {
    stand: PathBuf,
    text: Vec<u8>,
    lines: usize,
    fails_at: Option<usize>,
}

impl Write for Heard {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let line = self.lines;
        self.lines += 1;
        if self.fails_at == Some(line) {
            return Err(io::Error::from_raw_os_error(libc::EPIPE));
        }
        self.text.extend_from_slice(bytes);
        let text = String::from_utf8_lossy(bytes);
        if let Some((label, _)) = text
            .strip_prefix("- ")
            .and_then(|rest| rest.split_once(" (episode "))
        {
            fs::write(self.stand.join(dotted(label) + ".reported"), "").unwrap();
        }
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// One sweep's directory: `stand` for the roles' plans and records, `boot` with the boot
/// identity [`BOOT`], and an empty `proc`.
struct Place {
    root: PathBuf,
    _made: Option<Scratch>,
}

impl Place {
    fn new() -> Self {
        let made = Scratch::new("sweep");
        let place = Self::at_root(made.0.clone(), Some(made));
        fs::create_dir(place.at("stand")).unwrap();
        fs::create_dir(place.at("proc")).unwrap();
        fs::write(place.at("boot"), format!("{BOOT}\n")).unwrap();
        place
    }
    fn at_root(root: PathBuf, made: Option<Scratch>) -> Self {
        Self { root, _made: made }
    }
    fn at(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }
    fn expand(&self, text: &str) -> String {
        text.replace("{root}", self.root.to_str().unwrap())
    }
    /// `shown` writes the root as `{root}`, the boot identity as `{boot}` and each of `pids` as
    /// `{pid}`, and drops the line the test harness writes ahead of a role's own output.
    fn shown(&self, text: &str, pids: &[String]) -> String {
        let mut shown = text
            .replace(self.root.to_str().unwrap(), "{root}")
            .replace(BOOT, "{boot}")
            .replace("): running 1 test\n", "): ");
        for pid in pids {
            shown = shown.replace(pid, "{pid}");
        }
        shown
    }
    /// `lay` writes the manifest, creates directories and files, applies octal modes, and writes
    /// role plans under `stand`.
    fn lay(&self, row: &Value) {
        fs::write(self.at("manifest"), json::text(&manifest(row))).unwrap();
        let row = object(row);
        for name in row.get("dirs").map_or(&[][..], list) {
            fs::create_dir_all(self.at(string(name))).unwrap();
        }
        let members = |key: &str| row.get(key).map(object).into_iter().flat_map(Object::iter);
        for (name, text) in members("files") {
            let path = self.at(name.to_str().unwrap());
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, string(text)).unwrap();
        }
        for (name, mode) in members("modes") {
            let mode = u32::from_str_radix(string(mode), 8).unwrap();
            let path = self.at(name.to_str().unwrap());
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        }
        for (label, plan) in members("roles") {
            let name = dotted(label.to_str().unwrap()) + ".plan";
            fs::write(self.at("stand").join(name), json::text(plan)).unwrap();
        }
    }
    /// The words that start a stand-in role: the test executable with the one case [`ROLE`], then
    /// `--` and the stand-in directory.
    fn run(&self) -> Vec<OsString> {
        let mut run = vec![std::env::current_exe().unwrap().into_os_string()];
        run.extend(words(&[
            "--exact",
            ROLE,
            "--test-threads=1",
            "--nocapture",
            "-q",
            "--",
        ]));
        run.push(self.at("stand").into_os_string());
        run
    }
    fn heard(&self, fails_at: Option<usize>) -> Heard {
        Heard {
            stand: self.at("stand"),
            text: Vec::new(),
            lines: 0,
            fails_at,
        }
    }
    fn words(&self, row: &Value) -> Vec<OsString> {
        let args = list(field(row, "args")).iter();
        args.map(|word| self.expand(string(word)).into()).collect()
    }
    fn environ(&self, row: &Value) -> Environ {
        let named = object(field(row, "env")).iter();
        named
            .map(|(name, value)| (name.to_os().unwrap(), self.expand(string(value)).into()))
            .collect()
    }
    /// `swept` runs the row's sweep in this process with `run` as the role's leading words and a
    /// signal record of its own. When `row` contains `signal`, a thread records `signal.number`
    /// once the named role's `.ready` file exists. `swept` returns the sweep result and
    /// `heard.text` decoded as UTF-8.
    fn swept(&self, row: &Value, run: &[OsString], mut heard: Heard) -> (io::Result<u8>, String) {
        let environ = self.environ(row);
        let Parsed::Run(args) = read(&top(), &self.words(row), &environ) else {
            panic!("the row's words read as options")
        };
        let interrupt = Interrupt::new();
        let code = self.with_host(|host| {
            let sweep = Sweep {
                args: &args,
                environ: &environ,
                run,
                host,
                interrupt: &interrupt,
            };
            thread::scope(|scope| {
                if let Some(signal) = object(row).get("signal") {
                    let ready = dotted(string(field(signal, "ready"))) + ".ready";
                    let ready = self.at("stand").join(ready);
                    let (number, interrupt) = (number(field(signal, "number")), &interrupt);
                    scope.spawn(move || {
                        awaited(&ready);
                        interrupt.record(number);
                    });
                }
                let identity = || (UNIX_EPOCH + Duration::new(7, 13), 41);
                sweep.conduct(identity, || Ok(()), &mut heard)
            })
        });
        (code, String::from_utf8(heard.text).unwrap())
    }
    /// `died` returns the process ids in the `.pid` files of `stand`, which each role with `dies`
    /// writes ahead of its signal, in sorted order.
    fn died(&self) -> Vec<String> {
        let entries = fs::read_dir(self.at("stand")).unwrap();
        let paths = entries.map(|entry| entry.unwrap().path());
        let pids = paths.filter(|path| path.extension().is_some_and(|kind| kind == "pid"));
        let mut pids: Vec<String> = pids.map(|path| fs::read_to_string(path).unwrap()).collect();
        pids.sort();
        pids
    }
    fn with_host<T>(&self, body: impl FnOnce(&RoleHost<'_>) -> T) -> T {
        let kernel = Kernel::new(std::array::from_fn(|_| Text::new()), Text::new(), 0, [0, 0]);
        let (proc_root, sys_root, boot) = (self.at("proc"), self.at("sys"), self.at("boot"));
        body(&RoleHost {
            proc_root: &proc_root,
            sys_root: &sys_root,
            kernel: &kernel,
            boot: &boot,
        })
    }
    /// `markers` returns `custody` marker names in sorted order, each paired with its text, and
    /// the process IDs that the names `supervisor-<pid>.json` hold.
    fn markers(&self) -> (Vec<(String, String)>, Vec<String>) {
        let mut names: Vec<String> = fs::read_dir(self.at("custody"))
            .map(|entries| {
                let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
                names.filter(|name| name.ends_with(".json")).collect()
            })
            .unwrap_or_default();
        names.sort();
        let pid = |name: &String| {
            Some(
                name.strip_prefix("supervisor-")?
                    .strip_suffix(".json")?
                    .to_owned(),
            )
        };
        let pids: Vec<String> = names.iter().filter_map(pid).collect();
        let read = |name: &String| fs::read_to_string(self.at("custody").join(name)).unwrap();
        let markers = names.iter();
        let markers = markers.map(|name| (self.shown(name, &pids), self.shown(&read(name), &pids)));
        (markers.collect(), pids)
    }
    /// `started` returns the arguments recorded in `stand`, grouped and sorted by dotted role
    /// label.
    fn started(&self, pids: &[String]) -> Vec<(String, Vec<String>)> {
        let mut started = Vec::new();
        for entry in fs::read_dir(self.at("stand")).unwrap() {
            let name = entry.unwrap().file_name().into_string().unwrap();
            if let Some(label) = name.strip_suffix(".argv") {
                let argv = parsed(&fs::read_to_string(self.at("stand").join(&name)).unwrap());
                let argv = list(&argv)
                    .iter()
                    .map(|word| self.shown(string(word), pids));
                started.push((label.to_owned(), argv.collect()));
            }
        }
        started.sort();
        started
    }
}

/// The seconds the tool counts for one case's close beyond the 50 s the recorded script counts:
/// the tool's close also waits for the group behind its SIGKILL.
const CLOSE_BEYOND_THE_SCRIPT: f64 =
    CLOSE_SECONDS - (2.0 * hl::STOP_SECONDS + hl::CONTROLLER_SECONDS);

/// The exit and the standard output of a recorded result. The sweep writes its lines to one
/// stream, so the recorded standard error is held to the empty text.
fn pair(result: &Value) -> (i32, String) {
    let [code, out, err] = list(result) else {
        panic!("a recorded result holds an exit and two streams")
    };
    assert_eq!(string(err), "", "the recorded standard error");
    (number(code), string(out).to_owned())
}

fn replay(names: &[&str]) {
    for row in rows(names) {
        let place = Place::new();
        place.lay(&row);
        replayed(&place, &row);
    }
}

/// The roles that the recorded sweep of `row` started, each with its arguments, sorted by
/// dotted role label: the form of [`Place::started`].
fn starts(row: &Value) -> Vec<(String, Vec<String>)> {
    let mut recorded: Vec<(String, Vec<String>)> = object(field(row, "started"))
        .iter()
        .map(|(label, argv)| {
            let argv = list(argv).iter().map(|word| string(word).to_owned());
            (dotted(label.to_str().unwrap()), argv.collect())
        })
        .collect();
    recorded.sort();
    recorded
}

/// `replayed` sweeps the laid `row` in `place` and compares the sweep with the recording: the
/// exit and the lines, the markers a row records, and the second sweep of a row that records
/// one. `replayed` requires the `.argv` files in `stand` to match the roles and arguments in
/// `started` exactly.
fn replayed(place: &Place, row: &Value) {
    let name = string(field(row, "name"));
    let lock = object(row).get("lock");
    let _held = lock.map(|_| reserve_host(&place.at("custody")).unwrap().unwrap());
    let (code, text) = place.swept(row, &place.run(), place.heard(None));
    let (markers, pids) = place.markers();
    assert_eq!(
        place.died(),
        pids,
        "{name}: each marker names its dead role's process"
    );
    let got = (i32::from(code.unwrap()), place.shown(&text, &pids));
    let mut recorded = pair(field(row, "result"));
    if name == "budget-supported" {
        let script = "need up to 3975.0 s";
        assert!(recorded.1.contains(script), "{name}: {}", recorded.1);
        let beyond = 3975.0 + 2.0 * CLOSE_BEYOND_THE_SCRIPT;
        let tool = format!("need up to {} s", repr_float(beyond));
        recorded.1 = recorded.1.replace(script, &tool);
    }
    assert_eq!(got, recorded, "{name}");
    let recorded = starts(row);
    assert_eq!(place.started(&pids), recorded, "{name}");
    let reserved = object(field(row, "reserved"));
    assert_eq!(reserved.len(), recorded.len(), "{name}: the reservations");
    for (label, _) in &recorded {
        let held = fs::read_to_string(place.at("stand").join(format!("{label}.lock")));
        let count = reserved.get(&label.replacen('.', "/", 1)).map(json::text);
        assert_eq!(held.ok(), count, "{name}: {label} holds the reservation");
    }
    match field(row, "markers") {
        Value::Null => assert!(
            !place.at("custody").is_dir(),
            "{name}: no custody directory stands"
        ),
        recorded => {
            let recorded = object(recorded).iter();
            let recorded: Vec<(String, String)> = recorded
                .map(|(name, text)| (name.to_str().unwrap().to_owned(), string(text).to_owned()))
                .collect();
            assert!(
                place.at("custody").is_dir(),
                "{name}: the custody directory"
            );
            assert_eq!(markers, recorded, "{name}");
        }
    }
    match field(row, "again") {
        Value::Null => {}
        again => {
            let (code, text) = place.swept(row, &place.run(), place.heard(None));
            let got = (i32::from(code.unwrap()), place.shown(&text, &pids));
            assert_eq!(got, pair(again), "{name}, again");
        }
    }
}

const REFUSED: [&str; 16] = [
    "platform-unnamed",
    "platform-unknown",
    "platform-ambient",
    "manifest-malformed",
    "role-file-relative",
    "role-file-directory",
    "role-file-line",
    "roles-undeclared",
    "roles-blank",
    "custody-under-file",
    "custody-read-only",
    "role-file-lacks",
    "budget-supported",
    "budget-unsupported",
    "episode-invalid",
    "observer-log-stands",
];
const HOST_HELD: [&str; 2] = ["host-reserved", "custody-held"];
const GROUPS: [&str; 2] = ["groups-joined", "groups-apart"];
const BUDGET_MET: [&str; 1] = ["budget-met"];
const ROLE_HELD: [&str; 1] = ["role-held"];
const SUPERVISOR_DEAD: [&str; 1] = ["supervisor-dead"];
const KILL_ROLES: [&str; 4] = [
    "kill-sent",
    "kill-withheld",
    "kill-of-another-role",
    "kill-receipt-unnamed",
];
const SIGNALLED: [&str; 2] = ["interrupted-by-term", "interrupted-by-int"];
const WORDS: [&str; 2] = ["words-named", "words-default"];

/// Each recorded sweep row stands in one of the lists the replay cases run, and each listed name is
/// a recorded row.
#[test]
fn every_recorded_sweep_row_is_replayed_by_one_case() {
    let lists: [&[&str]; 9] = [
        &REFUSED,
        &HOST_HELD,
        &GROUPS,
        &BUDGET_MET,
        &ROLE_HELD,
        &SUPERVISOR_DEAD,
        &KILL_ROLES,
        &SIGNALLED,
        &WORDS,
    ];
    let mut replayed: Vec<&str> = lists
        .iter()
        .flat_map(|names| names.iter().copied())
        .collect();
    replayed.sort_unstable();
    let data = data();
    let mut recorded: Vec<&str> = list(field(&data, "sweeps"))
        .iter()
        .map(|row| string(field(row, "name")))
        .collect();
    recorded.sort_unstable();
    assert_eq!(replayed, recorded);
    assert_eq!(replayed.len(), 31);
    let second = |row: &&Value| field(row, "again") != &Value::Null;
    assert_eq!(
        list(field(&data, "sweeps")).iter().filter(second).count(),
        1
    );
}

#[test]
fn each_refusal_ahead_of_the_first_role_gives_its_recorded_line_and_exit() {
    replay(&REFUSED);
}

#[test]
fn a_reserved_host_and_a_held_marker_each_end_the_sweep_with_exit_4() {
    replay(&HOST_HELD);
}

/// In `groups-joined` the second and third profiles are both kept off the row, and the unrun
/// line of the third stands ahead of the second's report. In `groups-apart` the third runs on the
/// row, and its unrun line stands behind that report.
#[test]
fn consecutive_profiles_kept_off_the_row_start_as_one_group() {
    replay(&GROUPS);
}

#[test]
fn a_budget_the_roles_meet_admits_them_and_the_largest_exit_is_the_sweeps() {
    replay(&BUDGET_MET);
}

#[test]
fn a_role_that_exits_4_stops_its_group_and_every_later_role() {
    replay(&ROLE_HELD);
}

/// The recorded sweep of a role that exits 4, with the exit of a role of the lane in the place
/// of the stand-in's, as `refused_proof` of the ending step's cases runs it: in one row a role
/// whose stop proof was refused at its close and at its ending step, and in the other a role
/// whose close proved the stop and whose ending step's hold then met a record it could not
/// read, a directory at the record's name. The sweep ends with the recorded exit, each role
/// of the profile behind the held one has its recorded `unrun` line, the role of the profile
/// behind that one among them, and the sweep starts the roles the recording started and no
/// other.
///
/// The case rejects a role that ends such a case with exit 2: the sweep then starts the first
/// role of the next profile on the host. The second row rejects an ending step whose hold
/// returns the error of a read that failed ahead of its row.
#[test]
fn a_role_whose_stop_proof_is_refused_keeps_every_later_role_of_the_sweep_unrun() {
    for (close, unread) in [(true, false), (false, true)] {
        let faults = Faults {
            close,
            hold: true,
            boot: false,
            unread,
        };
        let ended = refused_proof("sweep-proof-refused", faults);
        let mut row = rows(&ROLE_HELD).remove(0);
        let Value::Object(members) = &mut row else {
            panic!("a recorded row is an object");
        };
        let Some(Value::Object(roles)) = members.get_mut("roles") else {
            panic!("the row holds its roles' plans");
        };
        let Some(Value::Object(plan)) = roles.get_mut("ena-pair/owner") else {
            panic!("the row holds the held role's plan");
        };
        let exit = crate::json::Integer::from(u64::from(ended.code));
        plan.insert("exit", Value::Integer(exit));
        let place = Place::new();
        place.lay(&row);
        let (code, text) = place.swept(&row, &place.run(), place.heard(None));
        let later = |text: &str| -> Vec<String> {
            let behind = |line: &&str| line.starts_with("- host-pair-two-owners-sigkill/");
            text.lines().filter(behind).map(str::to_owned).collect()
        };
        let (recorded_code, recorded) = pair(field(&row, "result"));
        assert_eq!(recorded_code, 4);
        assert_eq!(
            (ended.code, i32::from(code.unwrap()), later(&text)),
            (4, recorded_code, later(&recorded)),
            "unread {unread}"
        );
        assert_eq!(place.started(&[]), starts(&row), "unread {unread}");
    }
}

/// `fenced` asks admission of a sweep of another episode with the custody directory of a
/// role that has ended, as `ended` holds it, whose case's group has ended as well. The sweep
/// reads the role's process table again, which holds no record of the group, and the role's
/// boot identity. It requires that the sweep ends with exit 4 and the one line of a held
/// host, which names the fence that the role's lane left, that it starts no role, and that
/// the fence is the one entry of the custody directory behind it, with no group named in it
/// and with the case: the reading of the admission drops the group's marker with the group.
/// With `why` the ending step wrote that cause into the fence, and the line and the file hold
/// it with the release of a device stop. With none the cause could not be written: the line
/// and the file hold the words of the start.
fn fenced(ended: &Finished, why: Option<&str>) {
    fenced_at(ended.bench.root(), why);
}

/// `fenced_at` is [`fenced`] for the custody directory, the process table and the boot
/// identity under the scratch root `root`, as a bench and a lane's place lay them out.
pub(crate) fn fenced_at(root: &str, why: Option<&str>) {
    let place = Place::at_root(PathBuf::from(root), None);
    for planted in ["proc/1", "proc/7"] {
        if place.at(planted).exists() {
            fs::remove_dir_all(place.at(planted)).unwrap();
        }
    }
    fs::copy(place.at("boot_id"), place.at("boot")).unwrap();
    fs::create_dir(place.at("stand")).unwrap();
    let row = rows(&["words-default"]).remove(0);
    place.lay(&row);
    let (code, text) = place.swept(&row, &place.run(), place.heard(None));
    let fence = crate::hardware_run::ending::tests::fence();
    let custody = match why {
        Some(why) => format!(
            "unknown: the stop of the case's device functions is unproven: {why}; no mappings \
             file names its port; the host is left for an operator"
        ),
        None => "unknown: the::case was starting when its supervisor ended".to_owned(),
    };
    // The line names the condition of the start's file for every cause but the grace that a
    // ready case outlived, which alone carries the release by a shown stop.
    let release = removal(&custody);
    let line = format!(
        "an unknown group of host-pair/owner (episode e1): {custody}; remove \
         {root}/custody/{fence} once {release}"
    );
    // The sweep prints its list of held lines as Python prints a list of texts: a text that
    // holds an apostrophe stands between double quotes, and every other between apostrophes.
    let quote = if line.contains('\'') { '"' } else { '\'' };
    let held = format!(
        "custody held on this host: [{quote}{line}{quote}]; contain the groups and remove their \
         markers under {root}/custody before any role runs here\n"
    );
    assert_eq!((i32::from(code.unwrap()), text), (4, held));
    assert!(place.started(&[]).is_empty(), "the sweep starts no role");
    let (markers, _) = place.markers();
    let [(name, content)] = markers.as_slice() else {
        panic!(
            "the fence is the one entry, and the group's marker went with the group: {markers:?}"
        );
    };
    assert_eq!(*name, fence);
    let Value::Object(record) = parsed(content) else {
        panic!("the fence is an object: {content}");
    };
    assert_eq!(record.get("pgid"), Some(&Value::Null), "{content}");
    let stated = |text: &str| Some(Value::String(Text::from(text)));
    assert_eq!(
        record.get("case").cloned(),
        stated("the::case"),
        "{content}"
    );
    // The place's listing shows its own root as `{root}`.
    let shown = custody.replace(root, "{root}");
    assert_eq!(record.get("custody").cloned(), stated(&shown), "{content}");
    let named = (release != "its case is contained").then(|| Value::String(Text::from(release)));
    assert_eq!(record.get("release").cloned(), named, "{content}");
}

/// A role whose close proved the group stopped and was answered by a controller that
/// acknowledged nothing, and whose stop proof was then refused at its ending step's hold, as
/// `refused_proof` runs it, has ended, and so has its case's group. A
/// sweep of another episode then asks admission with the role's custody directory
/// ([`fenced`]). The fence that the ending step left still holds the host: the sweep ends
/// with exit 4 and the one line of a held host, which names the fence and its first cause,
/// and starts no role.
///
/// The case rejects an ending step that leaves a refused proof with the group's marker and a
/// row alone: the admission's reading then drops that marker, nothing holds the host, and the
/// sweep starts its first role in a boot where the stop of the case's device functions was
/// never shown.
#[test]
fn a_refused_stop_proof_holds_the_next_admission_of_its_custody_directory_for_the_device() {
    let faults = Faults {
        close: false,
        hold: true,
        boot: false,
        unread: false,
    };
    let ended = refused_proof("sweep-proof-fenced", faults);
    fenced(&ended, Some(UNACKNOWLEDGED));
}

/// A role whose stop proof was refused at its close, with no grace requested, and whose
/// ending step then held the stopped group and passed, as `refused_proof` runs it, has
/// ended, and so has its case's group. The fence holds the next admission of the role's
/// custody directory ([`fenced`]), and the sweep's line names the close's error.
///
/// The case rejects a lane that lifts the fence behind a close whose proof returned an
/// error: the ending step's hold then leaves the group's marker alone, the admission's
/// reading drops that marker with the group, and the sweep starts its first role.
#[test]
fn a_stop_proof_refused_at_the_close_alone_holds_the_next_admission_for_the_device() {
    let faults = Faults {
        close: true,
        hold: false,
        boot: false,
        unread: false,
    };
    let ended = refused_proof("sweep-close-fenced", faults);
    let why = unstopped(&unread_at_the_close(ended.bench.root()));
    fenced(&ended, Some(&why));
}

/// A role whose stop proof was refused at its close and at its ending step's hold, both
/// faults at once, has ended with its group, as `refused_proof` runs it. The fence holds the
/// next admission of the role's custody directory ([`fenced`]): the sweep's line and the
/// file's own `custody` name the close's error, the first cause, and the file names no
/// group.
///
/// The case rejects a lane that leaves a record of the group's shape at the name its row
/// gives for the device: such a record goes with the group at the admission's reading.
#[test]
fn a_stop_proof_refused_at_the_close_and_at_the_hold_holds_the_next_admission_for_the_device() {
    let faults = Faults {
        close: true,
        hold: true,
        boot: false,
        unread: false,
    };
    let ended = refused_proof("sweep-both-fenced", faults);
    let why = unstopped(&unread_at_the_close(ended.bench.root()));
    fenced(&ended, Some(&why));
}

/// A role whose kill the watch withheld for a custody notice, whose close then read clean
/// and whose ending step passed, with the writer of the fence's cause failing, as
/// `unwritten_at_a_clean_close` runs it, has ended with its group. The fence of the start
/// holds the next admission of the role's custody directory ([`fenced`]) with the words of
/// the start: no write at the close or at the ending step is what holds the host.
///
/// The case rejects a lane whose hold behind a withheld kill is a marker that it writes at
/// the close or at the ending step: with that writer failing the role ends with a row and no
/// file, and the sweep starts its first role in the same boot.
#[test]
fn a_withheld_kill_holds_the_next_admission_where_no_cause_could_be_written() {
    let ended = unwritten_at_a_clean_close("sweep-unwritten-fenced");
    fenced(&ended, None);
}

/// A role whose case exited 0 by itself beside a member of its group, and whose direct
/// containment of that group was refused, as `survivor_refused` runs it, has ended, and the
/// member has gone. The fence holds the next admission of the role's custody directory
/// ([`fenced`]), and the sweep's line names the containment's error.
///
/// The case rejects a lane that holds the host behind a refused proof on the close's road
/// alone: the direct containment of a case that exited by itself then leaves the group's
/// marker alone, which goes with the member, and the sweep starts its first role.
#[test]
fn a_survivor_whose_direct_containment_is_refused_holds_the_next_admission() {
    const NAME: &str = "a_survivor_whose_direct_containment_is_refused_holds_the_next_admission";
    if !crate::hardware_run::kill::tests::alone(module_path!(), NAME) {
        return;
    }
    crate::hardware_run::kill::tests::adopting();
    let ended = survivor_refused("sweep-survivor-fenced");
    let why = unstopped(&unread_at_the_close(ended.bench.root()));
    fenced(&ended, Some(&why));
}

/// A role whose close's stop proof ran to its limit with a member still running, and whose
/// ending step then held the stopped group, as `ended_role` runs it, has ended with its
/// group. The fence holds the next admission ([`fenced`]) with the runners as its cause.
///
/// The case rejects a lane that leaves the fence only where a step returned an error: the
/// group's marker then goes with the group, and the sweep starts its first role.
#[test]
fn a_stop_proof_that_ran_to_its_limit_holds_the_next_admission() {
    let faults = Faults {
        close: false,
        hold: false,
        boot: false,
        unread: false,
    };
    let ended = ended_role("sweep-runners-fenced", faults, Road::Runners);
    fenced(&ended, Some(RUNNING));
}

/// A role whose close proved the stop with no controller named, and whose ending step then
/// held the stopped group, as `ended_role` runs it, has ended with its group. The fence holds
/// the next admission ([`fenced`]): no controller acknowledged the case's containment.
///
/// The case rejects a lane that takes the stop of a case's processes for the stop of its
/// device functions: the group's marker then goes with the group, and the sweep starts its
/// first role.
#[test]
fn a_close_with_no_controller_holds_the_next_admission() {
    let faults = Faults {
        close: false,
        hold: false,
        boot: false,
        unread: false,
    };
    let ended = ended_role("sweep-uncontrolled-fenced", faults, Road::Uncontrolled);
    fenced(&ended, Some(UNACKNOWLEDGED));
}

/// The second sweep takes the reservation the first one closed. The case runs in a test process
/// of its own to isolate the reservation descriptor from a parallel test's child between its
/// fork and its exec.
#[test]
fn a_dead_supervisor_leaves_its_marker_which_holds_the_next_sweep() {
    let row = &rows(&SUPERVISOR_DEAD)[0];
    let name = "a_dead_supervisor_leaves_its_marker_which_holds_the_next_sweep";
    in_child(name, row, |place| replayed(place, row));
}

#[test]
fn a_kill_role_whose_receipt_shows_no_kill_is_the_one_that_frees_the_host() {
    replay(&KILL_ROLES);
}

#[test]
fn a_recorded_signal_reaches_the_running_role_and_keeps_the_later_roles_unrun() {
    replay(&SIGNALLED);
}

/// The recorded words of `words-named` read back through the role's own option reader with the
/// values the sweep was given.
#[test]
fn a_role_starts_with_the_sweeps_words_behind_its_own() {
    replay(&WORDS);
    let row = &rows(&["words-named"])[0];
    let argv = list(field(field(row, "started"), "clockbound-host/host")).iter();
    let argv: Vec<OsString> = argv.map(|word| string(word).into()).collect();
    let Parsed::Run(role) = super::super::options::read(&top(), &argv, || unreachable!()) else {
        panic!("the sweep's words read as a role's options")
    };
    assert_eq!(role.profile, "clockbound-host");
    assert_eq!(role.role, "host");
    assert_eq!(role.episode, "77-3-x86_64-nitro-ebs");
    assert_eq!(role.cargo, "a cargo");
    assert_eq!(role.observer, "{root}/obs");
    assert_eq!(role.controller, Some(Text::from("ctl --flag")));
    assert_eq!(role.environment, Some(PathBuf::from("{root}/env")));
}

/// A recorded `sent` is a boolean, or the name of the fault the recorded script ends in for a
/// case or a case list of a kind that holds no members; `sent_kill` counts each such receipt as a
/// kill.
#[test]
fn a_receipt_counts_as_a_kill_unless_each_of_its_cases_reads_without_one() {
    let data = data();
    let kills = list(field(&data, "kills"));
    assert_eq!(kills.len(), 26);
    let place = Place::new();
    let receipt = place.at("receipt.json");
    for row in kills {
        let _ = fs::remove_file(&receipt);
        if let Value::String(text) = field(row, "receipt") {
            fs::write(&receipt, text.to_str().unwrap()).unwrap();
        }
        let output = string(field(row, "output")).replace("{receipt}", receipt.to_str().unwrap());
        let recorded = match field(row, "sent") {
            Value::Bool(sent) => *sent,
            fault => {
                assert_eq!(string(fault), "TypeError", "{}", json::text(row));
                true
            }
        };
        let sent = sent_kill(&decoded(output.as_bytes()));
        assert_eq!(sent, recorded, "{}", json::text(row));
    }
    let frees = |row: &&Value| matches!(field(row, "sent"), Value::Bool(false));
    assert_eq!(kills.iter().filter(frees).count(), 7);
}

#[test]
fn a_roles_seconds_are_the_recorded_sum_for_every_role_of_the_committed_manifest() {
    let data = data();
    let committed = fs::read(hl::manifest_path(&top())).unwrap();
    assert_eq!(
        crate::red_green::tree::blob_id::<sha1::Sha1>(&committed),
        crate::hardware_lane::recorded::REPLAYED,
        "the committed manifest is the blob the rows replay over"
    );
    let document = manifest(&parsed(r#"{"supported": true}"#));
    let profiles = object(field(&document, "profiles"));
    let recorded = list(field(&data, "seconds"));
    assert_eq!(recorded.len(), 35);
    for row in recorded {
        let [profile, role, seconds] = list(row) else {
            panic!("a row holds a profile, a role and its seconds")
        };
        let (profile, role) = (string(profile), string(role));
        // Since the recording, the role `host` of `prerequisites` gained the two gated cases of
        // the arena's fork advice, each with a deadline of 300 s and a grace of 30 s. The
        // recorded script counts for a case its deadline, its grace, its 50 s close and five
        // observer operations of 5 s.
        let gained = if (profile, role) == ("prerequisites", "host") {
            2.0 * (300.0 + 30.0 + 50.0 + 5.0 * 5.0)
        } else {
            0.0
        };
        let (profile, role) = (Text::from(profile), Text::from(role));
        let roles = roles_of(profiles.get_text(&profile).unwrap());
        let declared = roles.get_text(&role).unwrap();
        let summed = role_seconds(&profile, roles, &role, declared);
        let beyond = CLOSE_BEYOND_THE_SCRIPT * cases(object(declared)).len() as f64;
        let script = seconds_of(seconds).expect("a recorded sum is a number");
        assert_eq!(summed, script + gained + beyond, "{profile}/{role}");
    }
}

#[test]
fn a_roles_output_decodes_with_replacement_and_reads_each_return_as_a_line_feed() {
    assert_eq!(decoded(b"a\xffb\r\nc\rd\n"), "a\u{fffd}b\nc\nd\n");
}

const CREDITS: &str =
    "- a profile credits only through `judge` over every role's receipt; a sweep credits none\n";
const FAILED: &str = "failed while its roles started or reported";

/// A row over the committed manifest cut to `keep`, with `env` as the sweep's environment and
/// `roles` as the stand-in plans; each argument is JSON text.
fn local(env: &str, keep: &str, roles: &str) -> Value {
    let args = r#"["--manifest", "{root}/manifest", "--custody", "{root}/custody",
        "--artifacts", "{root}/artifacts", "--platform", "x86_64-nitro-ebs"]"#;
    let row = format!(r#"{{"args": {args}, "env": {env}, "keep": {keep}, "roles": {roles}}}"#);
    parsed(&row)
}

fn bind() -> String {
    format!("{OPERATORS_BIND}\n")
}

#[test]
fn a_manifest_that_cannot_be_read_is_refused_with_its_path() {
    let place = Place::new();
    let args = r#"{"args": ["--manifest", "{root}/absent", "--platform", "x"], "env": {}}"#;
    let (code, text) = place.swept(&parsed(args), &place.run(), place.heard(None));
    let line = "rejected input: the hardware manifest '{root}/absent' cannot be read: No such file \
                or directory (os error 2)\n";
    assert_eq!((code.unwrap(), place.shown(&text, &[]).as_str()), (2, line));
}

/// A name that holds a carriage return and a line feed, U+2028 and the no-break space U+00A0, and
/// the same name as a one-line answer writes it. A sweep that writes a line with [`RAW`] as it
/// stands writes more than one line. One that replaces a line feed alone leaves the carriage
/// return and U+2028, at each of which a reader of lines ends a line, and one that writes the line
/// through `text::escaped` writes U+00A0 as `\xa0`.
const RAW: &str = "a\r\nb\u{2028}c\u{a0}d";
const ESCAPED: &str = "a\\r\\nb\\u2028c\u{a0}d";

/// `row` with one edit: the manifest's profile `name` is the JSON text `profile`.
fn with_profile(mut row: Value, name: &str, profile: &str) -> Value {
    let path = ["profiles", name].map(|name| Value::String(name.into()));
    let edit = vec![Value::Array(path.into()), Value::String(profile.into())];
    let Value::Object(members) = &mut row else {
        panic!("a row is an object")
    };
    members.insert("edits", Value::Array(vec![Value::Array(edit)]));
    row
}

/// The refusal ahead of the first role is one line whatever a name in it holds: the manifest
/// declares an empty profile under [`RAW`], and the check's refusal names it as the manifest does.
#[test]
fn a_name_that_holds_a_line_feed_leaves_the_sweep_s_refusal_on_one_line() {
    let place = Place::new();
    let args = r#"{"args": ["--manifest", "{root}/manifest", "--platform", "x"], "env": {}}"#;
    let row = with_profile(parsed(args), RAW, "{}");
    place.lay(&row);
    let (code, text) = place.swept(&row, &place.run(), place.heard(None));
    let line = format!("rejected input: malformed hardware manifest: profile {ESCAPED}\n");
    assert_eq!((code.unwrap(), text), (2, line));
}

/// A role's `unrun` line is one line whatever the manifest's names hold: the manifest declares a
/// copy of the profile `clockbound-host` under [`RAW`], which the check admits, and the host is
/// provisioned for the first profile's role alone.
#[test]
fn a_role_whose_name_holds_a_line_feed_leaves_its_unrun_line_whole() {
    let place = Place::new();
    let row = local(
        r#"{"KESTRIKE_HARDWARE_ROLES": "clockbound-host/host", "KESTRIKE_EPISODE": "e1"}"#,
        r#"["clockbound-host"]"#,
        r#"{"clockbound-host/host": {"says": "host\n"}}"#,
    );
    let copy = json::text(field(field(&manifest(&row), "profiles"), "clockbound-host"));
    let row = with_profile(row, RAW, &copy);
    place.lay(&row);
    let (code, text) = place.swept(&row, &place.run(), place.heard(None));
    let lines = format!(
        "{}- {ESCAPED}/host: unrun; this host is not provisioned for it\n- clockbound-host/host \
         (episode e1): host\n{CREDITS}",
        bind()
    );
    assert_eq!((code.unwrap(), place.shown(&text, &[])), (0, lines));
}

/// A row over the committed manifest whose custody directory is [`RAW`] under the place's root,
/// with `env` as the sweep's environment and `laid`, the JSON text of the row's further members.
fn raw_custody(env: &str, laid: &str) -> Value {
    let custody = json::text(&Value::String(format!("{{root}}/{RAW}").into()));
    let row = format!(
        r#"{{"args": ["--manifest", "{{root}}/manifest", "--custody", {custody}, "--artifacts",
            "{{root}}/artifacts", "--platform", "x86_64-nitro-ebs"], "env": {env}, {laid}}}"#
    );
    parsed(&row)
}

/// The environment of a sweep on a host provisioned for the committed profile's one owner.
const OWNER: &str = r#"{"KESTRIKE_HARDWARE_ROLES": "spdk-volume/owner"}"#;

/// The line of a reserved host is one line whatever the custody directory's name holds: the line
/// names the reservation's file under that directory as the sweep was given it.
#[test]
fn a_custody_path_that_holds_a_line_feed_leaves_the_reserved_host_s_line_whole() {
    let place = Place::new();
    let name = json::text(&Value::String(RAW.into()));
    let row = raw_custody(OWNER, &format!(r#""dirs": [{name}]"#));
    place.lay(&row);
    let _held = reserve_host(&place.at(RAW)).unwrap().unwrap();
    let (code, text) = place.swept(&row, &place.run(), place.heard(None));
    let line = format!(
        "another sweep or FIS controller holds this host through {{root}}/{ESCAPED}/fis.lock\n"
    );
    assert_eq!((code.unwrap(), place.shown(&text, &[])), (4, line));
}

/// The line of a host that a marker holds is one line whatever the custody directory's name
/// holds. The line names the directory twice: in the marker's text, which is a `repr` and writes
/// U+00A0 as `\xa0`, and behind it as the sweep was given it.
#[test]
fn a_custody_path_that_holds_a_line_feed_leaves_the_held_marker_s_line_whole() {
    let place = Place::new();
    let marker = json::text(&Value::String(format!("{RAW}/x.json").into()));
    let row = raw_custody(OWNER, &format!(r#""files": {{{marker}: "not json"}}"#));
    place.lay(&row);
    let (code, text) = place.swept(&row, &place.run(), place.heard(None));
    let line = format!(
        "custody held on this host: ['{{root}}/a\\r\\nb\\u2028c\\xa0d/x.json (unreadable)']; contain \
         the groups and remove their markers under {{root}}/{ESCAPED} before any role runs here\n"
    );
    assert_eq!((code.unwrap(), place.shown(&text, &[])), (4, line));
}

/// A marker of the running boot over a group whose recorded member's `stat` record is a directory
/// holds the sweep: the read fails with an error that is no absence, so the member may live. The
/// sweep leaves the marker, starts no role and names the record and the error in its line. A census
/// that takes the failed read for an ended process removes the marker, and the sweep starts the
/// host's role.
#[test]
fn a_marker_whose_member_s_record_cannot_be_read_holds_the_sweep() {
    let place = Place::new();
    let row = local(
        r#"{"KESTRIKE_HARDWARE_ROLES": "clockbound-host/host", "KESTRIKE_EPISODE": "e1"}"#,
        r#"["clockbound-host"]"#,
        r#"{"clockbound-host/host": {"says": "host\n"}}"#,
    );
    place.lay(&row);
    let marker = format!(
        r#"{{"profile": "p", "role": "r", "episode": "e", "custody": "c", "pgid": 800,
            "boot": "{BOOT}", "members": {{"800": 1}}}}"#
    );
    fs::create_dir(place.at("custody")).unwrap();
    fs::write(place.at("custody/800.json"), marker).unwrap();
    fs::create_dir_all(place.at("proc/800/stat")).unwrap();
    let (code, text) = place.swept(&row, &place.run(), place.heard(None));
    assert!(
        place.at("custody/800.json").exists(),
        "the sweep's census removed the marker of a group whose member's record cannot be read"
    );
    assert!(
        place.started(&[]).is_empty(),
        "a role started on the held host"
    );
    let line = format!(
        "custody held on this host: ['process group 800 of p/r (episode e): c; the census could \
         not decide whether the group is gone, so {{root}}/custody/800.json is judged held: \
         {{root}}/proc/800/stat cannot be read: {}']; contain the groups and remove their markers \
         under {{root}}/custody before any role runs here\n",
        io::Error::from_raw_os_error(libc::EISDIR)
    );
    assert_eq!((code.unwrap(), place.shown(&text, &[])), (4, line));
}

/// The two lines a sweep writes of a role whose supervisor a signal ended are each one line
/// whatever the role's label and the custody directory hold. The label holds ESC, which the
/// variable of the provisioned roles admits, and the place holds no boot identity, so the
/// marker's write fails and its line names the custody directory, [`RAW`], as the sweep was given
/// it. The role's report ahead of the two lines names the label as it stands.
#[test]
fn a_dead_supervisor_s_custody_line_and_its_unwritten_marker_s_line_are_each_one_line() {
    let place = Place::new();
    let env = r#"{"KESTRIKE_HARDWARE_ROLES": "clock\u001bbound/host", "KESTRIKE_EPISODE": "e1"}"#;
    let laid = r#""keep": [], "roles": {"clock\u001bbound/host": {"says": "dying\n", "dies": 9}}"#;
    let committed = manifest(&parsed("{}"));
    let copy = json::text(field(field(&committed, "profiles"), "clockbound-host"));
    let row = with_profile(raw_custody(env, laid), "clock\u{1b}bound", &copy);
    place.lay(&row);
    fs::remove_file(place.at("boot")).unwrap();
    let (code, text) = place.swept(&row, &place.run(), place.heard(None));
    let lines = format!(
        "{}- clock\u{1b}bound/host (episode e1): dying\n- clock\\x1bbound/host: custody unknown; \
         its supervisor died by signal 9 and its case's process group may still run\n- \
         clock\\x1bbound/host: the custody marker could not be written under \
         {{root}}/{ESCAPED}: the boot identity at {{root}}/boot is unreadable, so no custody \
         marker can be written\n{CREDITS}",
        bind()
    );
    assert_eq!((code.unwrap(), place.shown(&text, &[])), (4, lines));
}

#[test]
fn a_sweep_with_no_named_episode_names_one_for_its_process_and_the_wall_clock() {
    let place = Place::new();
    let row = local(
        r#"{"KESTRIKE_HARDWARE_ROLES": "clockbound-host/host"}"#,
        r#"["clockbound-host"]"#,
        r#"{"clockbound-host/host": {"says": "host\n"}}"#,
    );
    place.lay(&row);
    let (code, text) = place.swept(&row, &place.run(), place.heard(None));
    let line = "- clockbound-host/host (episode local-41-7000000013): host\n";
    let lines = format!("{}{line}{CREDITS}", bind());
    assert_eq!((code.unwrap(), place.shown(&text, &[])), (0, lines));
}

/// The program the sweep is given is absent, so the first start fails with no role started.
#[test]
fn a_start_that_fails_refuses_the_sweep_and_names_its_group() {
    let place = Place::new();
    let row = local(
        r#"{"KESTRIKE_HARDWARE_ROLES": "ena-pair/owner", "KESTRIKE_EPISODE": "e1"}"#,
        r#"["clockbound-host", "ena-pair"]"#,
        r#"{"ena-pair/owner": {"says": "never\n"}}"#,
    );
    place.lay(&row);
    let absent = [place.at("absent").into_os_string()];
    let (code, text) = place.swept(&row, &absent, place.heard(None));
    let lines = format!(
        "{}- clockbound-host/host: unrun; this host is not provisioned for it\nrejected input: \
         profile clockbound-host, ena-pair {FAILED} ([Errno 2] No such file or directory); its 0 \
         started roles were stopped and collected\n",
        bind()
    );
    assert_eq!((code.unwrap(), place.shown(&text, &[])), (2, lines));
    assert_eq!(place.started(&[]), []);
}

/// The refusal of a group whose start failed is one line whatever its profiles' names hold: the
/// group is the profile `clockbound-host`, whose role's start fails, and its copy under [`RAW`],
/// and the refusal names both.
#[test]
fn a_start_that_fails_names_a_profile_whose_name_holds_a_line_feed_on_one_line() {
    let place = Place::new();
    let row = local(
        r#"{"KESTRIKE_HARDWARE_ROLES": "clockbound-host/host", "KESTRIKE_EPISODE": "e1"}"#,
        r#"["clockbound-host"]"#,
        r#"{"clockbound-host/host": {"says": "never\n"}}"#,
    );
    let copy = json::text(field(field(&manifest(&row), "profiles"), "clockbound-host"));
    let row = with_profile(row, RAW, &copy);
    place.lay(&row);
    let absent = [place.at("absent").into_os_string()];
    let (code, text) = place.swept(&row, &absent, place.heard(None));
    let lines = format!(
        "{}rejected input: profile clockbound-host, {ESCAPED} {FAILED} ([Errno 2] No such file or \
         directory); its 0 started roles were stopped and collected\n",
        bind()
    );
    assert_eq!((code.unwrap(), place.shown(&text, &[])), (2, lines));
}

/// The write of the owner's line fails while the client still runs. `client` is the client's
/// plan, and the returned values are the exit, the lines and the markers.
fn report_fails(client: &str) -> (u8, String, Vec<(String, String)>) {
    let owner = r#"{"awaits": ["ena-pair/client"], "says": "owner\n"}"#;
    reports_fail(owner, client, 1)
}

/// `reports_fail` sweeps the profile `ena-pair` with the plans `owner` and `client`, and the
/// write call `fails_at`, counted from 0, returns `EPIPE`.
fn reports_fail(owner: &str, client: &str, fails_at: usize) -> (u8, String, Vec<(String, String)>) {
    let place = Place::new();
    let roles = format!(r#"{{"ena-pair/owner": {owner}, "ena-pair/client": {client}}}"#);
    let row = local(
        r#"{"KESTRIKE_HARDWARE_ROLES": "ena-pair/owner ena-pair/client", "KESTRIKE_EPISODE": "e1"}"#,
        r#"["ena-pair"]"#,
        &roles,
    );
    place.lay(&row);
    let (code, text) = place.swept(&row, &place.run(), place.heard(Some(fails_at)));
    let (markers, pids) = place.markers();
    assert_eq!(
        place.died(),
        pids,
        "each marker names its dead role's process"
    );
    (code.unwrap(), place.shown(&text, &pids), markers)
}

const CLIENT: &str = "- ena-pair/client (episode e1): signal 15\n";
const STOPPED: &str = "([Errno 32] Broken pipe); its 2 started roles were stopped and collected";

#[test]
fn a_report_that_fails_stops_and_collects_the_roles_and_refuses_the_sweep() {
    let lines = format!(
        "{}{CLIENT}rejected input: profile ena-pair {FAILED} {STOPPED}\n",
        bind()
    );
    assert_eq!(
        report_fails(r#"{"term": true, "exit": 5}"#),
        (2, lines, Vec::new())
    );
}

#[test]
fn a_report_that_fails_beside_a_role_that_exits_4_names_the_held_role() {
    let lines = format!(
        "{}{CLIENT}- profile ena-pair {FAILED} {STOPPED}; custody stays with ['ena-pair/client \
         (custody held)']; contain the groups before releasing their memory\n",
        bind()
    );
    assert_eq!(
        report_fails(r#"{"term": true, "exit": 4}"#),
        (4, lines, Vec::new())
    );
}

#[test]
fn a_report_that_fails_beside_a_dead_supervisor_marks_it_and_names_it() {
    let custody = "unknown; its supervisor died by signal 9";
    let lines = format!(
        "{}{CLIENT}- profile ena-pair {FAILED} {STOPPED}; custody stays with ['ena-pair/client \
         (custody {custody})']; contain the groups before releasing their memory\n",
        bind()
    );
    let marker = format!(
        "{{\"boot\": \"{{boot}}\", \"custody\": \"{custody}\", \"episode\": \"e1\", \"pgid\": null, \
         \"profile\": \"ena-pair\", \"role\": \"client\", \"supervisor\": {{pid}}}}\n"
    );
    let markers = vec![("supervisor-{pid}.json".to_owned(), marker)];
    assert_eq!(
        report_fails(r#"{"term": true, "dies": 9}"#),
        (4, lines, markers)
    );
}

#[test]
fn a_report_that_fails_behind_a_reported_dead_supervisor_writes_its_marker_again() {
    let custody = "unknown; its supervisor died by signal 9";
    let lines = format!(
        "{}- ena-pair/owner (episode e1): dying\n- ena-pair/owner: custody {custody} and its \
         case's process group may still run\n- profile ena-pair {FAILED} {STOPPED}; custody stays \
         with ['ena-pair/owner (custody {custody})']; contain the groups before releasing their \
         memory\n",
        bind()
    );
    let marker = format!(
        "{{\"boot\": \"{{boot}}\", \"custody\": \"{custody}\", \"episode\": \"e1\", \"pgid\": null, \
         \"profile\": \"ena-pair\", \"role\": \"owner\", \"supervisor\": {{pid}}}}\n"
    );
    let markers = vec![("supervisor-{pid}.json".to_owned(), marker)];
    let owner = r#"{"awaits": ["ena-pair/client"], "says": "dying\n", "dies": 9}"#;
    let client = r#"{"term": true, "exit": 5}"#;
    assert_eq!(reports_fail(owner, client, 3), (4, lines, markers));
}

#[test]
fn help_and_a_usage_fault_end_the_sweep_ahead_of_its_checks() {
    let place = Place::new();
    let call = |args: &[&str]| {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code =
            place.with_host(|host| sweep(&top(), &words(args), &[], host, &mut out, &mut err));
        let text = |bytes| String::from_utf8(bytes).unwrap();
        (code.unwrap(), text(out), text(err))
    };
    let refused = |message: &str| {
        (
            2,
            String::new(),
            format!("{USAGE}\n{TOOL}: error: {message}\n"),
        )
    };
    assert_eq!(call(&["-h"]), (0, HELP.to_owned(), String::new()));
    let seconds = "argument --budget-seconds: ";
    assert_eq!(
        call(&["--budget-seconds", "soon"]),
        refused(&format!("{seconds}invalid finite_seconds value: 'soon'"))
    );
    assert_eq!(
        call(&["--budget-seconds", "inf"]),
        refused(&format!(
            "{seconds}'inf' is not a finite duration of zero or more seconds"
        ))
    );
    assert_eq!(call(&["extra"]), refused("unrecognized arguments: extra"));
}

/// `in_child` lays `row` in a new place and runs the case `name` again in a test process of its
/// own, whose environment holds the row's variables in place of the caller's sweep variables and
/// names the place. That process claims the start and calls `body` with the place.
fn in_child(name: &str, row: &Value, body: impl FnOnce(&Place)) {
    if let (Some(_), Some(root)) = (started_again(TOKEN), std::env::var_os(ROOT)) {
        body(&Place::at_root(PathBuf::from(root), None));
        return;
    }
    let place = Place::new();
    place.lay(row);
    let mut command = Command::new(std::env::current_exe().unwrap());
    for ambient in ["ROLES", "OBSERVER", "CONTROLLER", "PLATFORM"] {
        command.env_remove(format!("KESTRIKE_HARDWARE_{ambient}"));
    }
    for ambient in ["KESTRIKE_EPISODE", "GITHUB_RUN_ID", "GITHUB_RUN_ATTEMPT"] {
        command.env_remove(ambient);
    }
    command.envs(place.environ(row)).env(ROOT, &place.root);
    rerun(command, module_path!(), name, TOKEN);
}

/// The public entry registers its own handlers: the test process sends itself SIGTERM once the
/// role is ready, and the role reports the signal the sweep sent on.
#[test]
fn a_sigterm_sent_to_the_sweeps_process_reaches_its_running_role() {
    let row = &rows(&["interrupted-by-term"])[0];
    let name = "a_sigterm_sent_to_the_sweeps_process_reaches_its_running_role";
    in_child(name, row, |place| {
        let ready = place.at("stand").join("clockbound-host.host.ready");
        let (mut heard, mut err) = (place.heard(None), Vec::new());
        let (args, run) = (place.words(row), place.run());
        let code = thread::scope(|scope| {
            scope.spawn(|| {
                awaited(&ready);
                // SAFETY: `kill` takes two integers; the target is this process's own id.
                assert_eq!(unsafe { libc::kill(libc::getpid(), libc::SIGTERM) }, 0);
            });
            place.with_host(|host| sweep(&top(), &args, &run, host, &mut heard, &mut err))
        });
        let text = String::from_utf8(heard.text).unwrap();
        let got = (i32::from(code.unwrap()), place.shown(&text, &[]));
        assert_eq!(got, pair(field(row, "result")));
        assert_eq!(err, b"");
    });
}

/// The test process ignores SIGCHLD once the role has started, so the kernel reaps the role's
/// supervisor at its exit and the sweep's wait fails. The sweep marks the role and returns 4.
#[test]
fn a_role_whose_exit_cannot_be_read_holds_the_host_under_its_marker() {
    let row = local(
        r#"{"KESTRIKE_HARDWARE_ROLES": "clockbound-host/host", "KESTRIKE_EPISODE": "e1"}"#,
        r#"["clockbound-host"]"#,
        r#"{"clockbound-host/host": {"awaits": ["go/now"], "says": "host\n"}}"#,
    );
    let name = "a_role_whose_exit_cannot_be_read_holds_the_host_under_its_marker";
    in_child(name, &row, |place| {
        let stand = place.at("stand");
        let (code, text) = thread::scope(|scope| {
            scope.spawn(|| {
                awaited(&stand.join("clockbound-host.host.argv"));
                // SAFETY: `signal` takes a signal number and a disposition constant and touches
                // no memory of the caller.
                unsafe { libc::signal(libc::SIGCHLD, libc::SIG_IGN) };
                fs::write(stand.join("go.now.ready"), "").unwrap();
            });
            place.swept(&row, &place.run(), place.heard(None))
        });
        let (markers, pids) = place.markers();
        let unread =
            "unknown; its supervisor's exit was not read: No child processes (os error 10)";
        let lines = format!(
            "{}- profile clockbound-host {FAILED} ([Errno 10] No child processes); its 1 started \
             roles were stopped and collected; custody stays with [\"clockbound-host/host (custody \
             {unread})\"]; contain the groups before releasing their memory\n",
            bind()
        );
        assert_eq!((code.unwrap(), place.shown(&text, &pids)), (4, lines));
        let marker = format!(
            "{{\"boot\": \"{{boot}}\", \"custody\": \"{unread}\", \"episode\": \"e1\", \"pgid\": null, \
             \"profile\": \"clockbound-host\", \"role\": \"host\", \"supervisor\": {{pid}}}}\n"
        );
        assert_eq!(markers, [("supervisor-{pid}.json".to_owned(), marker)]);
    });
}

/// A FIFO with no writer at the name a role printed for its receipt is no readable receipt: the
/// sweep's read of it returns inside the case's bound and counts the role's kill as sent, which
/// holds the host, as every receipt the sweep cannot read does. A read that opens the name with
/// a blocking open waits for a writer, and the bound fails the case. So does a receipt of one
/// byte more than the budget of a receipt, whose cases name no kill: it is read as no receipt,
/// where the same receipt within the budget frees the host.
///
/// A printed path whose last component is empty or `.` names no regular file: the kernel gives
/// the receipt's path with `/` or `/.` behind it no file. Such a path holds the host, where the
/// receipt's own path frees it. A read that opens the pure form of the printed path, which
/// drops such a component, reads the receipt ahead of it and frees the host.
#[test]
fn a_receipt_the_sweep_cannot_read_holds_the_host_and_its_open_waits_for_no_writer() {
    let place = Place::new();
    let pipe = place.at("pipe.json");
    crate::hardware_run::kill::tests::fifo(&pipe);
    let named = format!("receipt: {}\n", pipe.display());
    let sent = crate::gameday::test_support::within_deadline("the sweep's read", move || {
        sent_kill(&decoded(named.as_bytes()))
    });
    assert!(sent, "a FIFO at the receipt's name holds the host");
    let receipt = place.at("receipt.json");
    let named = format!("receipt: {}\n", receipt.display());
    let budget = crate::hardware_host::RECEIPT_BYTES;
    for (length, held) in [(budget, false), (budget + 1, true)] {
        let mut text = br#"{"hardware": {"cases": [{"id": "c"}]}}"#.to_vec();
        text.resize(length, b' ');
        crate::hit_gate::test_support::fitting(&receipt, text.len());
        fs::write(&receipt, text).unwrap();
        assert_eq!(sent_kill(&decoded(named.as_bytes())), held, "{length}");
    }
    fs::write(&receipt, br#"{"hardware": {"cases": [{"id": "c"}]}}"#).unwrap();
    for (behind, held) in [("", false), ("/", true), ("/.", true)] {
        let named = format!("receipt: {}{behind}\n", receipt.display());
        assert_eq!(sent_kill(&decoded(named.as_bytes())), held, "{behind:?}");
    }
}

/// A custody directory whose status does not read behind the preflight that listed it starts
/// no role. The sweep's boot identity stands at a FIFO, so its reading of the markers waits
/// in its read of the identity, behind the preflight and the reservation. A second thread
/// then takes the search permission from the directory's parent and answers the identity.
/// The status of the directory does not read, which is no reading of a directory with no
/// marker: the sweep is refused with the directory's name and starts no role, while a
/// fence of this boot stands in that directory.
///
/// The case rejects an admission that takes a directory whose status does not read for
/// one that holds no marker: the sweep then starts its role.
#[test]
fn a_custody_directory_whose_status_does_not_read_behind_the_preflight_starts_no_role() {
    use crate::hardware_run::kill::tests::{alone, answered, fifo, writer};
    const NAME: &str =
        "a_custody_directory_whose_status_does_not_read_behind_the_preflight_starts_no_role";
    if !alone(module_path!(), NAME) {
        return;
    }
    let place = Place::new();
    fs::remove_file(place.at("boot")).unwrap();
    fifo(&place.at("boot"));
    let fence = format!(
        r#"{{"boot":"{BOOT}","case":"the::case","custody":"unknown: an earlier case","episode":"e0","pgid":null,"profile":"spdk-volume","role":"owner","supervisor":7}}"#
    );
    let fence = json::text(&Value::String(Text::from(fence.as_str())));
    let laid = format!(
        r#""files": {{"guard/custody/starting-7.json": {fence}}},
            "roles": {{"spdk-volume/owner": {{"says": "started\n"}}}}"#
    );
    let custody = json::text(&Value::String("{root}/guard/custody".into()));
    let row = parsed(&format!(
        r#"{{"args": ["--manifest", "{{root}}/manifest", "--custody", {custody}, "--artifacts",
            "{{root}}/artifacts", "--platform", "x86_64-nitro-ebs"], "env": {OWNER}, {laid}}}"#
    ));
    place.lay(&row);
    let (guard, boot) = (place.at("guard"), place.at("boot"));
    let closed = |mode: u32| fs::set_permissions(&guard, fs::Permissions::from_mode(mode));
    let (code, text) = thread::scope(|scope| {
        scope.spawn(|| {
            let identity = writer(&boot);
            closed(0o000).unwrap();
            answered(identity, format!("{BOOT}\n").as_bytes());
        });
        place.swept(&row, &place.run(), place.heard(None))
    });
    closed(0o755).unwrap();
    assert!(place.started(&[]).is_empty(), "no role starts: {text}");
    let shown = place.shown(&text, &[]);
    assert_eq!(code.unwrap(), 2, "{shown}");
    assert!(
        shown.starts_with("rejected input: ") && shown.contains("the custody directory"),
        "{shown}"
    );
}

/// `leave` writes a file into the stand-in's custody directory at the role's end, as a role
/// of the lane leaves one: a record of the sweep's boot with no process group, for the
/// role `profile`/`role`. With `fence` it is the file of a lane's start, under the name
/// `starting-<this process>.json` and with this process as its `supervisor`. With
/// `unreadable` it writes no file and takes every permission from the custody directory, so
/// no listing of it passes. Every other
/// word is the file's name, and the record names no supervisor.
fn leave(custody: &Path, profile: &str, role: &str, left: &str) {
    if left == "unreadable" {
        fs::set_permissions(custody, fs::Permissions::from_mode(0o000)).unwrap();
        return;
    }
    let own = std::process::id();
    let (name, supervisor) = match left {
        "fence" => (
            format!("starting-{own}.json"),
            format!(r#","supervisor":{own}"#),
        ),
        name => (name.to_owned(), String::new()),
    };
    let record = format!(
        r#"{{"boot":"{BOOT}","case":"the::case","custody":"unknown: left by a stand-in","episode":"e1","pgid":null,"profile":"{profile}","role":"{role}"{supervisor}}}"#
    );
    fs::write(custody.join(name), record + "\n").unwrap();
}

/// `lane_role` ends the stand-in as a role of the lane that ran one case over the custody
/// directory `custody` and the boot identity of the sweep's place.
///
/// With `signal` it is a role as [`Bench`] runs one: the case's leader dies by a SIGKILL of
/// its own and leaves no member, the role ends through its own `finish`, which writes its
/// lines, and the process exits with the code that `finish` returned.
///
/// With `unwind` the lane's ending step unwinds: the case exits 0, and the lane's clock
/// panics at its first reading behind the watch's return, which is the ending step's. The
/// panic leaves this process through the test harness, which exits with 101.
fn lane_role(custody: &Path, how: &str) -> ! {
    use crate::hardware_run::lane::tests::{Hooked, case, entry, role};
    use crate::hardware_run::role::{Ending, UNCREDITED};
    let root = custody.parent().unwrap();
    let boot = root.join("boot");
    match how {
        "signal" => {
            let mut bench = Bench::new("sweep-lane-role", profile("{}", "{}"));
            bench.place.custody = custody.to_owned();
            bench.args.custody = custody.to_owned();
            bench.place.boot.clone_from(&boot);
            bench.set("out", "");
            bench.set("then", "kill -KILL $$\n");
            let host = bench.host();
            let mut execution = bench.execution(&host, &[], Path::new("/proc"));
            let ran = run(&mut execution, &bench);
            let halt = ran
                .halt
                .map_or(Ok(UNCREDITED), |code| Err(Ending::Halt(code)));
            let code = execution.finish(halt, &mut io::stdout(), &mut io::stderr());
            std::process::exit(i32::from(code.unwrap()));
        }
        "unwind" => {
            let armed = std::cell::Cell::new(false);
            let mut clocks = Hooked::new();
            clocks.on_read = Box::new(|_| assert!(!armed.get(), "the ending step unwinds"));
            let interrupt = Interrupt::new();
            let host = crate::hardware_run::lane::Host {
                custody,
                boot: &boot,
                observer: OsStr::new(""),
            };
            let (table, owner) = (Path::new("/proc"), role("owner", "{}"));
            let made = crate::hardware_run::Lane::new_over(&host, table, owner, &interrupt, clocks);
            let mut lane = made.unwrap_or_else(|error| panic!("the lane is made: {error}"));
            let argv = crate::hardware_run::kill::tests::shell("exit 0");
            let environ: Environ = vec![("PATH".into(), "/usr/bin:/bin".into())];
            let (out, err) = (root.join("stand/lane.out"), root.join("stand/lane.err"));
            let start = crate::hardware_run::Start {
                argv: &argv,
                environ: &environ,
                cwd: None,
                stdout: &out,
                stderr: &err,
            };
            let mut entry = entry();
            let started = lane.supervise(&case("60"), &mut entry, &start);
            let mut supervised = started.unwrap_or_else(|error| panic!("the case starts: {error}"));
            armed.set(true);
            let ended = lane.end(&mut supervised, &mut entry);
            unreachable!("the ending step unwinds, and did not return {ended:?}");
        }
        other => panic!("no lane role {other}"),
    }
}

/// A row of two batches over the committed manifest: `clockbound-host/host` with `plan` as
/// its stand-in's plan, and behind it `spdk-volume/owner`, whose stand-in says `never`.
fn two_batches(plan: &str) -> Value {
    let provisioned = r#"{"KESTRIKE_EPISODE": "e1",
        "KESTRIKE_HARDWARE_ROLES": "clockbound-host/host spdk-volume/owner"}"#;
    let plans = format!(
        r#"{{"clockbound-host/host": {plan}, "spdk-volume/owner": {{"says": "never\n"}}}}"#
    );
    let mut row = local(provisioned, r#"["clockbound-host", "spdk-volume"]"#, &plans);
    // With the recorded edits that make the platform row a supported one, each profile that
    // runs on the row is a batch of its own.
    let Value::Object(members) = &mut row else {
        panic!("a row is an object");
    };
    members.insert("supported", Value::Bool(true));
    row
}

/// The sweep of [`two_batches`] with `plan`, which has to end with exit 4, to leave the role
/// of the later batch unrun for a held host, and to start the first batch's role alone.
/// It returns the sweep's lines and the custody directory's files.
fn later_batch_unrun(plan: &str) -> (String, Vec<(String, String)>) {
    let place = Place::new();
    let row = two_batches(plan);
    place.lay(&row);
    let (code, text) = place.swept(&row, &place.run(), place.heard(None));
    assert_eq!(code.unwrap(), 4, "{plan}: {text}");
    let unrun = "- spdk-volume/owner: unrun; custody is held or unknown\n";
    assert!(text.contains(unrun), "{plan}: {text}");
    let started = place.started(&[]).into_iter().map(|(label, _)| label);
    assert_eq!(
        started.collect::<Vec<_>>(),
        ["clockbound-host.host"],
        "{plan}: {text}"
    );
    (text, place.markers().0)
}

/// A role whose case dies by a signal and leaves no member, in a sweep of two batches. The
/// role is one of the lane, as [`lane_role`] runs it with `signal`: its case's leader dies by
/// SIGKILL, no controller is configured, and its ending step passes. Such an end shows
/// nothing of the case's device functions: the role leaves its fence and ends with exit 4,
/// the sweep ends with exit 4, and the role of the later batch does not start.
///
/// The case rejects a lane that lifts the fence of a case that ended by itself whatever
/// its status: the role then ends with exit 1, and the sweep starts the later batch.
#[test]
fn a_role_whose_case_dies_by_a_signal_keeps_the_later_batch_of_the_sweep_unrun() {
    let (text, markers) = later_batch_unrun(r#"{"lane": "signal"}"#);
    let [(name, fence)] = markers.as_slice() else {
        panic!("the role's fence is the one file: {markers:?}\n{text}");
    };
    assert!(
        name.starts_with("starting-") && fence.contains("the case died by signal 9"),
        "{name}: {fence}"
    );
    let custody = "custody unknown: the stop of the case's device functions is unproven: the \
                   case died by signal 9, which shows no stop";
    assert!(text.contains(custody), "{text}");
}

/// A role whose ending step unwinds, in a sweep of two batches. The role is one of the
/// lane, as [`lane_role`] runs it with `unwind`: its process ends with 101 and with no
/// line of custody, and the fence that its start wrote stands. The sweep reads the custody
/// directory behind the role's end, takes the role as held for the file that names its
/// process, ends with exit 4 and does not start the role of the later batch.
///
/// The case rejects a sweep that judges a role by its exit alone: it starts the later
/// batch behind the exit 101.
#[test]
fn a_role_whose_ending_step_unwinds_keeps_the_later_batch_of_the_sweep_unrun() {
    let (text, markers) = later_batch_unrun(r#"{"lane": "unwind"}"#);
    let fence = markers
        .iter()
        .find(|(name, _)| name.starts_with("starting-"));
    let (name, fence) = fence.unwrap_or_else(|| panic!("the fence stands: {markers:?}\n{text}"));
    assert!(
        fence.contains("the::case was starting when its supervisor ended"),
        "{name}: {fence}"
    );
    assert!(
        text.contains("- clockbound-host/host: custody ") && text.contains(name.as_str()),
        "the sweep names the role's file: {text}"
    );
}

/// A role that ends with exit 1 and leaves the file of its lane's start, beside a role of
/// its batch that still runs. The sweep reads the custody directory behind the role's end:
/// the file names the role's process, so the role counts as held whatever its exit. The
/// sweep sends SIGTERM to the role beside it, keeps every later role unrun and ends with
/// exit 4, as the recorded sweep of a role that exits 4 does.
///
/// The case rejects a sweep that takes an exit 1 for no hold: the role beside it then runs
/// to its own end with no signal, and the later batch starts.
#[test]
fn a_role_that_leaves_its_fence_counts_as_held_whatever_its_exit() {
    let mut row = rows(&ROLE_HELD).remove(0);
    let Value::Object(members) = &mut row else {
        panic!("a recorded row is an object");
    };
    let Some(Value::Object(roles)) = members.get_mut("roles") else {
        panic!("the row holds its roles' plans");
    };
    let Some(Value::Object(plan)) = roles.get_mut("ena-pair/owner") else {
        panic!("the row holds the held role's plan");
    };
    plan.insert("exit", Value::Integer(crate::json::Integer::from(1u64)));
    plan.insert("leaves", Value::String(Text::from("fence")));
    let place = Place::new();
    place.lay(&row);
    let (code, text) = place.swept(&row, &place.run(), place.heard(None));
    // A stand-in is a case of this test program, whose harness prints a line of its own
    // ahead of the stand-in's.
    let text = text.replace("): running 1 test\n", "): ");
    let lines = |text: &str, head: &str| -> Vec<String> {
        let wanted = |line: &&str| line.starts_with(head);
        text.lines().filter(wanted).map(str::to_owned).collect()
    };
    let (recorded_code, recorded) = pair(field(&row, "result"));
    assert_eq!((i32::from(code.unwrap()), recorded_code), (4, 4), "{text}");
    for head in ["- host-pair-two-owners-sigkill/", "- ena-pair/client "] {
        assert_eq!(lines(&text, head), lines(&recorded, head), "{text}");
    }
    assert_eq!(place.started(&[]), starts(&row), "{text}");
}

/// A file that holds the host and names no role of the sweep, left behind the first batch,
/// keeps the later batch unrun: a file with no process group and no supervisor, and the
/// marker of a kill, which is such a file under its own name. Behind every batch
/// the sweep reads the custody directory by its admission's judgment, and a file that holds
/// is a hold on this host. The role that left it ended with exit 0, and the sweep ends with
/// exit 4.
///
/// The case rejects a sweep that asks its admission once: it starts the later batch over a
/// file that would refuse its next admission.
#[test]
fn a_file_that_holds_behind_a_batch_keeps_the_later_batch_unrun() {
    for left in ["stray.json", "killed-e1.json"] {
        let plan = format!(r#"{{"says": "ok\n", "leaves": "{left}"}}"#);
        let (text, markers) = later_batch_unrun(&plan);
        let names: Vec<&str> = markers.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, [left], "{text}");
        assert!(text.contains(left), "the sweep names the file: {text}");
    }
}

/// An exit 4 that the sweep read from a role stays the sweep's result, whichever line fails
/// to be written behind it. The role of the first of two batches ends with exit 4, and one
/// write of the sweep's output fails with `EPIPE`: the role's own report, the `unrun` line
/// of the later batch's role, or the sweep's last line. Each sweep ends with 4 and starts
/// the first batch's role alone.
///
/// The case rejects a sweep that judges a failed write by the roles of the batch in hand:
/// behind the first batch that batch is empty, so a failed `unrun` line ends the sweep as
/// rejected input, and a failed last line ends it with the write's error.
#[test]
fn an_exit_4_that_the_sweep_read_stays_its_result_whichever_line_fails_behind_it() {
    for fails_at in 1..=4 {
        let place = Place::new();
        let row = two_batches(r#"{"says": "held\n", "exit": 4}"#);
        place.lay(&row);
        let (code, text) = place.swept(&row, &place.run(), place.heard(Some(fails_at)));
        assert_eq!(code.ok(), Some(4), "write {fails_at}: {text}");
        let started = place.started(&[]).into_iter().map(|(label, _)| label);
        assert_eq!(
            started.collect::<Vec<_>>(),
            ["clockbound-host.host"],
            "write {fails_at}: {text}"
        );
    }
}

/// A custody directory that cannot be read behind a role's end counts as held. The role of
/// the first of two batches ends with exit 0 and takes every permission from the custody
/// directory, so the sweep's read behind the role's end cannot list it. The sweep writes the
/// line of a custody that is unknown for the role, keeps the role of the later batch unrun
/// for a held host and ends with exit 4.
///
/// The case rejects a sweep that takes a directory it cannot read for one with no file: it
/// starts the later batch on a host of which it knows nothing.
#[test]
fn a_custody_directory_that_cannot_be_read_behind_a_role_s_end_counts_as_held() {
    let place = Place::new();
    let custody = place.at("custody");
    let row = two_batches(r#"{"says": "ok\n", "leaves": "unreadable"}"#);
    place.lay(&row);
    let (code, text) = place.swept(&row, &place.run(), place.heard(None));
    // The directory is given back ahead of each assertion, so the place can be removed.
    fs::set_permissions(&custody, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(code.unwrap(), 4, "{text}");
    let unknown = "- clockbound-host/host: custody unknown; the custody directory could not be \
                   read behind its end: ";
    assert!(text.contains(unknown), "{text}");
    let unrun = "- spdk-volume/owner: unrun; custody is held or unknown\n";
    assert!(text.contains(unrun), "{text}");
    let started = place.started(&[]).into_iter().map(|(label, _)| label);
    assert_eq!(
        started.collect::<Vec<_>>(),
        ["clockbound-host.host"],
        "{text}"
    );
}
