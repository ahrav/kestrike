use std::ffi::CString;
use std::fs::{File, Metadata};
use std::io;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

use super::command::Call;
use crate::hardware_host::{self, BOOT_ID, Clocks, System};
use crate::measure::reader::{self, Value};
use crate::measure::samples::PHASES;
use crate::measure::tape::quoted;
use crate::measure::workload::{CONCURRENCY_MAX, Shape};
use crate::measure::{input, sha256};
use crate::text::Text;
use crate::tools::measure_pair::object;
use crate::verify_receipts::open_at;

const RECORD: &str = "cell-record";
const IDENTITY: &str = "cell-identity";
const FORM: u64 = 1;
const ALIKE: &str = "phases class seed tools_sha256 volume_rates shape clock compare pool_bytes concurrency fills_in_flight journal journal_opening bodies bounds recovery_share";
const QUEUED: [&str; 6] = [
    "compare",
    "clock",
    "journal",
    "phases",
    "shape_selected",
    "pool_bytes",
];
const CLASSES: [&str; 4] = ["baseline", "noise", "characterization", "candidate"];
const PATTERN_BYTES: u128 = 1 << 26;
/// The word that a record's `bodies` holds for the number of the processor that checks fragments:
/// each owner of a host has another.
const CHECKER: &str = "another than the owner's";
pub(super) const TEXT_MAX_BYTES: u64 = 1 << 20;
const PRODUCT: &str = "/sys/devices/virtual/dmi/id/product_name";
const HOST_TIME_INO: u64 = 0xEFFF_FFFA;

pub(super) struct Refusal {
    pub(super) word: &'static str,
    pub(super) serial: Option<String>,
    pub(super) why: String,
}

impl Refusal {
    pub(super) fn within(self, name: &str) -> Refusal {
        let why = format!("{name}: {}", self.why);
        Refusal { why, ..self }
    }
}

impl Refusal {
    pub(super) fn of(mut self, serial: &str) -> Refusal {
        self.serial = Some(serial.to_owned());
        self
    }
}

impl From<String> for Refusal {
    fn from(why: String) -> Refusal {
        refusal("missing", why)
    }
}

pub(super) fn refusal(word: &'static str, why: impl Into<String>) -> Refusal {
    let (serial, why) = (None, why.into());
    Refusal { word, serial, why }
}

pub(super) struct Host {
    pub(super) product: Option<String>,
    pub(super) boot_id: String,
    pub(super) booted_s: i64,
    pub(super) now_us: u64,
}

pub(super) fn in_host_time(namespaces: &Path) -> io::Result<bool> {
    let (time, mnt) = (namespaces.join("time"), namespaces.join("mnt"));
    match time.symlink_metadata() {
        Err(why) if why.kind() == io::ErrorKind::NotFound => mnt.symlink_metadata().map(|_| true),
        _ => Ok(time.metadata()?.ino() == HOST_TIME_INO),
    }
}

pub(super) fn host(namespaces: &Path) -> Result<Host, String> {
    let host_time = in_host_time(namespaces);
    if !host_time.map_err(|error| format!("the time namespace is not read: {error}"))? {
        return Err("this command is in another time namespace than the host's".to_owned());
    }
    let plain = |text: Option<Text>| text.and_then(|text| text.to_str().map(str::to_owned));
    let boot_id = plain(hardware_host::boot_id(Path::new(BOOT_ID)));
    let product = plain(hardware_host::read(Path::new(PRODUCT)));
    let stat = plain(hardware_host::read(Path::new("/proc/stat"))).unwrap_or_default();
    let booted_s = stat.lines().find_map(|line| line.strip_prefix("btime "));
    let booted_s = booted_s.and_then(|at| at.parse().ok());
    let now = System.monotonic_ns();
    let now = now.map_err(|error| format!("the monotonic clock is not read: {error}"))?;
    Ok(Host {
        product: product.filter(|name| !name.is_empty()),
        boot_id: boot_id.ok_or(format!("{BOOT_ID} holds no boot ID"))?,
        booted_s: booted_s.ok_or("/proc/stat holds no btime")?,
        now_us: now / 1_000,
    })
}

pub(super) fn opened(dir: &File, file: &str, limit: u64) -> Result<(Metadata, Vec<u8>), String> {
    let read = || -> io::Result<(Metadata, Vec<u8>)> {
        let flags = input::O_NONBLOCK | input::O_NOCTTY;
        let opened = open_at(Some(dir), &CString::new(file)?, flags)?;
        let meta = opened.metadata()?;
        if !meta.is_file() || meta.len() > limit {
            let other = format!("it is no regular file of at most {limit} bytes");
            return Err(io::Error::other(other));
        }
        let room = input::reserved(meta.len() as usize)?;
        let bytes = input::filled(opened, room, meta.len())?;
        Ok((meta, bytes))
    };
    read().map_err(|error| format!("{file}: {error}"))
}

pub(super) struct Members(String, Vec<(String, Value)>);

impl Members {
    fn read(dir: &File, file: &str) -> Result<(Metadata, Members), String> {
        let (meta, bytes) = opened(dir, file, TEXT_MAX_BYTES)?;
        match reader::parse(&bytes) {
            Ok(Value::Object(held)) => Ok((meta, Members(file.to_owned(), held))),
            Ok(_) => Err(format!("{file} holds no JSON object")),
            Err(fault) => Err(format!("{file}: {fault}")),
        }
    }

    pub(super) fn member(&self, key: &str) -> Result<&Value, String> {
        let held = self.1.iter().find(|(name, _)| name == key);
        let lacks = || format!("{} lacks the member {key}", self.0);
        held.map(|(_, value)| value).ok_or_else(lacks)
    }

    fn other(&self, key: &str, form: &str) -> String {
        format!("{} holds no {form} as the member {key}", self.0)
    }

    fn known(&self, key: &str, form: &str, held: bool) -> Result<(), String> {
        held.then_some(()).ok_or_else(|| self.other(key, form))
    }

    fn text(&self, key: &str, form: &str, held: impl Fn(&str) -> bool) -> Result<&str, String> {
        match self.member(key)? {
            Value::Text(text) if held(text) => Ok(text),
            _ => Err(self.other(key, form)),
        }
    }

    fn number(&self, key: &str) -> Result<u64, String> {
        match self.member(key)? {
            Value::Integer(number) => Ok(*number),
            _ => Err(self.other(key, "whole number")),
        }
    }

    fn object(&self, key: &str) -> Result<Members, String> {
        match self.member(key)? {
            Value::Object(held) => Ok(Members(format!("{} {key}", self.0), held.clone())),
            _ => Err(self.other(key, "object")),
        }
    }

    pub(super) fn holds(&self, key: &str, taken: Value, word: &'static str) -> Result<(), Refusal> {
        let found = self.member(key)?;
        if std::mem::discriminant(found) != std::mem::discriminant(&taken) {
            return Err(self.other(key, "value of the known form").into());
        }
        if *found == taken {
            return Ok(());
        }
        let (file, stated, takes) = (&self.0, shown(found), shown(&taken));
        let why = format!("{file} reads {key} {stated} and not {takes}");
        Err(refusal(word, why))
    }

    fn of_run(&self, run: &str, cycle: u64, build: [&str; 2]) -> Result<(), Refusal> {
        let text = |text: &str| Value::Text(text.to_owned());
        self.holds("form", Value::Integer(FORM), "unlike")?;
        self.holds("run", text(run), "stale")?;
        self.holds("cycle", Value::Integer(cycle), "stale")?;
        self.holds("commit", text(build[0]), "stale")?;
        self.holds("executable_sha256", text(build[1]), "stale")?;
        Ok(())
    }

    fn shaped(&mut self, concurrency: u64) -> Result<(), String> {
        if *self.member("shape")? == Value::Null {
            return Ok(());
        }
        let mut shape = self.object("shape")?;
        shape.text("sha256", "SHA-256", sha256::is_hex)?;
        shape.1.retain(|(name, _)| name != "sha256");
        shape.1.sort_by(|(one, _), (next, _)| one.cmp(next));
        let mut known = shape.1.clone();
        let joins = |join: u64| join > 0 && join >> 32 == 0 && join.is_multiple_of(4096);
        let joined = |value: &Value| matches!(value, Value::Integer(join) if joins(*join));
        known.retain(|(name, value)| name != "write_join" || !joined(value));
        let stated = |value: &Value| matches!(value, Value::Bool(true));
        let placed = |name: &str| matches!(name, "best_fit" | "hold_full");
        known.retain(|(name, value)| !placed(name) || !stated(value));
        let read = Shape::read(shown(&Value::Object(known)).as_bytes());
        let read = read.map_err(|why| format!("{} holds another form of shape: {why}", self.0))?;
        let commands = read.read_commands().min(read.metadata_commands());
        let served = commands > 0 && u64::from(read.read_ops()) >= concurrency;
        self.known("shape", "counts that the cell takes", served)?;
        self.1.retain(|(name, _)| name != "shape");
        self.1.push(("shape".to_owned(), Value::Object(shape.1)));
        Ok(())
    }

    fn serving(&self) -> Result<(), Refusal> {
        if *self.member("serving").unwrap_or(&Value::Null) == Value::Null {
            let why = "states no serving, so its owner served under a clock that stood still";
            return Err(refusal("serving", format!("{} {why}", self.0)));
        }
        let serving = self.object("serving")?;
        serving.holds("clock", Value::Text("boottime".to_owned()), "missing")?;
        for key in ["period_us", "deadline_us", "start_gap_us_max"] {
            serving.number(key)?;
        }
        let reports = serving.object("reports")?;
        for key in ["sent", "ended", "given_up"] {
            reports.number(key)?;
        }
        serving.object("answer_us")?;
        Ok(())
    }

    fn rated(&self, key: &str, form: &str, counts: &[&str]) -> Result<(), String> {
        if self.member(key).is_err() {
            return Ok(());
        }
        let held = self.object(key)?;
        let mut above = held.1.len() == counts.len();
        for count in counts {
            above &= held.number(count)? > 0;
        }
        self.known(key, form, above)
    }

    fn bodied(&mut self) -> Result<(), String> {
        if self.member("bodies").is_err() {
            return Ok(());
        }
        let mut bodies = self.object("bodies")?;
        let known = |word: &str| matches!(word, "whole" | "fragments");
        let whole = bodies.text("word", "known word", known)? == "whole";
        let alone = !whole || bodies.1.len() == 1;
        self.known("bodies", "word whole alone or fragments", alone)?;
        let whole = bodies.1.iter().all(|(_, value)| undivided(value));
        self.known("bodies", "object of whole numbers", whole)?;
        for (name, value) in &mut bodies.1 {
            if name == "checker_cpu" && matches!(value, Value::Integer(_)) {
                *value = Value::Text(CHECKER.to_owned());
            }
        }
        self.1.retain(|(name, _)| name != "bodies");
        self.1.push(("bodies".to_owned(), Value::Object(bodies.1)));
        Ok(())
    }

    fn part(&self, key: &str) -> Result<Option<Members>, String> {
        match self.member(key) {
            Err(_) | Ok(Value::Null) => Ok(None),
            Ok(_) => self.object(key).map(Some),
        }
    }

    fn queued(&self) -> Result<Option<[u64; 2]>, Refusal> {
        let io = self.part("io")?;
        let Some(queue) = io.map_or(Ok(None), |io| io.part("queue"))? else {
            return Ok(None);
        };
        let (asked, held) = (queue.number("pairs_requested")?, queue.number("pairs")?);
        if asked != held {
            let why = format!(
                "{} states {held} queue pairs where {asked} were asked",
                queue.0
            );
            return Err(refusal("queue", why));
        }
        Ok(Some([asked, held]))
    }

    fn generator(&self, bound: u64) -> Result<(u128, [u128; 3]), Refusal> {
        let refused = |why: String| refusal("generator", format!("{} {why}", self.0));
        self.member("generator")?;
        let generator = self.object("generator");
        let generator = generator.map_err(|_| refused("states no generator".to_owned()))?;
        let part = |key: &str| generator.number(key).map(u128::from);
        let (pattern, pattern_us) = (part("pattern_bytes")?, part("pattern_us")?);
        let (compared, hit_bytes) = (part("compared_bytes")?, part("hit_bytes")?);
        let (span_us, ppm) = (part("span_us")?, part("share_ppm")?);
        let (cost, whole) = (compared * pattern_us, PATTERN_BYTES * span_us);
        let share = cost.checked_div(whole);
        let share = share.map(|times| times * 1_000_000 + cost % whole * 1_000_000 / whole);
        let edges = self.member("compare") == Ok(&Value::Text("edges".to_owned()));
        let least = if edges { hit_bytes.min(1) } else { hit_bytes };
        let uncompared = compared < least || (!edges && hit_bytes == 0 && compared > 0);
        if pattern != PATTERN_BYTES || pattern_us == 0 || uncompared || share != Some(ppm) {
            let why = format!("states a generator's share of {ppm} that its members do not give");
            return Err(refused(why));
        }
        if ppm >= u128::from(bound) {
            let why = format!("states that the harness took {ppm} ppm of the owner's time");
            return Err(refused(format!("{why}, at or above the bound of {bound}")));
        }
        Ok((ppm, [span_us, hit_bytes, compared]))
    }
}

/// The numbers inside `value` are whole at each depth, as `shown` prints them.
fn undivided(value: &Value) -> bool {
    match value {
        Value::Decimal(_) => false,
        Value::Array(held) => held.iter().all(undivided),
        Value::Object(held) => held.iter().all(|(_, value)| undivided(value)),
        _ => true,
    }
}

pub(super) fn listed(items: impl Iterator<Item = String>) -> String {
    format!("[{}]", items.collect::<Vec<_>>().join(", "))
}

pub(super) fn shown(value: &Value) -> String {
    match value {
        Value::Null => "null".to_owned(),
        Value::Bool(held) => held.to_string(),
        Value::Integer(number) => number.to_string(),
        Value::Text(text) => quoted(text),
        Value::Object(held) => object(held.iter().map(|(key, held)| (key.clone(), shown(held)))),
        Value::Array(held) => listed(held.iter().map(shown)),
        Value::Decimal(_) => "a value of another form".to_owned(),
    }
}

pub(super) fn volume(serial: &str) -> Option<&str> {
    let digits = serial.strip_prefix("vol-").or(serial.strip_prefix("vol"))?;
    let hex = digits.bytes().all(|byte| byte.is_ascii_hexdigit());
    (hex && !digits.is_empty()).then_some(digits)
}

pub(super) fn drive_name(kind: &str, serial: &str) -> String {
    let volume = volume(serial).filter(|_| matches!(kind, "ebs" | "hdd"));
    volume.map_or(serial.to_owned(), |digits| format!("vol{digits}"))
}

/// `namespace` extracts the namespace number from a kernel node name of the form
/// `nvme<controller>n<namespace>`.
pub(super) fn namespace(node: &str) -> Option<&str> {
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    let (controller, number) = node.strip_prefix("nvme")?.split_once('n')?;
    (digits(controller) && digits(number)).then_some(number)
}

fn one_drive(kind: &str, one: &str, other: &str) -> bool {
    drive_name(kind, one) == drive_name(kind, other)
}

pub(super) struct Unit {
    pub(super) dir: File,
    place: (u64, u64),
    pub(super) record: Members,
    identity: Members,
    serial: String,
    pub(super) cpu: u64,
    pub(super) generator_ppm: u128,
    pub(super) saturation: [u128; 3],
    pub(super) short: bool,
    pub(super) queue: Option<[u64; 2]>,
}

impl Unit {
    fn read(dir: File, place: (u64, u64), serial: &str, call: &Call) -> Result<Unit, Refusal> {
        let (asked, workload, host) = call;
        let (meta, mut record) = Members::read(&dir, RECORD)?;
        let (at, booted) = (meta.mtime(), host.booted_s);
        if at < booted {
            let why = format!("{RECORD} was last modified at {at}, ahead of this boot at {booted}");
            return Err(refusal("stale", why));
        }
        let text = |text: &str| Value::Text(text.to_owned());
        let build = [asked.commit.as_str(), &asked.executable];
        record.of_run(&asked.run, asked.cycle, build)?;
        let (exit, mut failed) = (record.number("exit")?, String::new());
        for mark in "cut teardown unstopped release judge limit unsynced".split(' ') {
            match record.member(mark) {
                Err(_) if exit != 0 || mark == "unsynced" => {}
                Ok(Value::Null) if mark != "unsynced" => {}
                stated => failed += &format!(" with the {mark} {}", shown(stated?)),
            }
        }
        if exit != 0 || !failed.is_empty() {
            return Err(format!("{RECORD} reads exit {exit}{failed}").into());
        }
        record.text("kernel_read", "text", |_| true)?;
        let five = PHASES.map(|phase| text(phase.word()));
        let phases = record.member("phases");
        let short = matches!(phases, Ok(Value::Array(held)) if *held == five[..3]);
        if phases.is_ok() && !short {
            record.holds("phases", Value::Array(five.into()), "unlike")?;
        }
        let measures = record.number("measures")?;
        let (ran, form, counted, verdict) = if short {
            (&PHASES[..3], "count of 0", measures == 0, text("none"))
        } else {
            (&PHASES[..], "judged line", measures > 0, Value::Null)
        };
        record.known("measures", form, counted)?;
        record.holds("verdict", verdict, "missing")?;
        let drained = record.object("gets_reported_from_draining")?;
        for phase in ran {
            let counts = drained.object(phase.word())?;
            counts.holds("hit", Value::Integer(0), "missing")?;
        }
        let own = drained.1.len() == ran.len();
        let form = "count of the phases that ran alone";
        record.known("gets_reported_from_draining", form, own)?;
        record.holds("workload_sha256", text(workload.sha256()), "unlike")?;
        record.holds("kind", text(workload.kind()), "unlike")?;
        if workload.kind() == "ebs" {
            record.serving()?;
        }
        let (generator_ppm, saturation) = record.generator(asked.bound_ppm)?;
        let (meta, mut identity) = Members::read(&dir, IDENTITY)?;
        identity.holds("form", Value::Integer(FORM), "unlike")?;
        identity.holds("run", text(&asked.run), "stale")?;
        identity.holds("cycle", Value::Integer(asked.cycle), "stale")?;
        let found = identity.text("serial", "text", |_| true)?.to_owned();
        if !one_drive(workload.kind(), &found, serial) {
            let why = format!("{IDENTITY} names the drive {}", quoted(&found));
            return Err(refusal("another-drive", why));
        }
        let span = workload.volume_gib().checked_mul(1 << 30);
        let span = span.ok_or(refusal("unlike", "FILE's span passes 2^64 bytes"))?;
        identity.holds("bytes", Value::Integer(span), "unlike")?;
        let node = |n: &str| !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric());
        identity.text("namespace", "name of letters and digits", node)?;
        let named = meta.mtime() >= booted;
        (identity.1).retain(|(name, _)| named || name != "namespace");
        record.shaped(workload.concurrency())?;
        let class = record.text("class", "known class", |class| CLASSES.contains(&class))?;
        let runs = !short || class == "characterization";
        record.known("phases", "list that its class runs", runs)?;
        record.text("tools_sha256", "SHA-256", sha256::is_hex)?;
        record.text("samples_sha256", "SHA-256", sha256::is_hex)?;
        let seeded = workload.seeds().contains(&record.number("seed")?);
        record.known("seed", "seed of the workload file", seeded)?;
        let modes = &["whole", "edges"][..=usize::from(class == "characterization")];
        for (key, words) in [("compare", modes), ("journal", &["open", "closed"])] {
            if record.member(key).is_ok() {
                record.text(key, "word of its class", |word| words.contains(&word))?;
            }
        }
        if record.member("clock").is_ok() {
            record.text("clock", "text of a clock", |word| word != "unstated")?;
        }
        if record.member("fills_in_flight").is_ok() {
            let fills = record.number("fills_in_flight")?;
            record.known("fills_in_flight", "count above 0", fills > 0)?;
            let bounded = fills <= CONCURRENCY_MAX;
            record.known("fills_in_flight", "count of 1024 or less", bounded)?;
        }
        let pool = record.member("pool_bytes").unwrap_or(&Value::Null);
        let pool = matches!(pool, Value::Null | Value::Integer(_));
        record.known("pool_bytes", "whole number or null", pool)?;
        if *record.member("concurrency").unwrap_or(&Value::Null) != Value::Null {
            let slots = Value::Integer(workload.concurrency());
            record.holds("concurrency", slots, "unlike")?;
        }
        record.rated(
            "volume_rates",
            "pair of rates above 0",
            &["operations", "bytes_per_s"],
        )?;
        record.rated("bounds", "pair of counts above 0", &["gets", "fills"])?;
        record.rated(
            "recovery_share",
            "share of counts above 0",
            &["bytes", "interval", "owners"],
        )?;
        record.bodied()?;
        let selected = record.member("shape_selected").unwrap_or(&Value::Null);
        let selected = matches!(selected, Value::Null | Value::Bool(_));
        record.known("shape_selected", "boolean", selected)?;
        let queue = record.queued()?;
        let cpus = record.object("cpus")?;
        let cpu = cpus.number("owner")?;
        record.known("cpus", "owner of 32 bits", cpu >> 32 == 0)?;
        let io = record.member("io").is_ok();
        let io = io.then(|| record.object("io")).transpose()?;
        if io.is_some_and(|io| io.member("queue").is_ok()) {
            for key in QUEUED {
                record.member(key)?;
            }
            record.number("concurrency")?;
        }
        if cpus.member("node").is_ok() {
            record.member("fills_in_flight")?;
        }
        Ok(Unit {
            dir,
            place,
            record,
            identity,
            serial: found,
            cpu,
            generator_ppm,
            saturation,
            short,
            queue,
        })
    }

    pub(super) fn stated(&self, key: &str) -> String {
        let drive = ["serial", "namespace", "bytes"].contains(&key);
        let file = if drive { &self.identity } else { &self.record };
        file.member(key).map_or("null".to_owned(), shown)
    }

    /// A member that the record lacks reads as null.
    fn compared(&self, key: &str) -> &Value {
        self.record.member(key).unwrap_or(&Value::Null)
    }

    fn distinct(&self, other: &Unit, named: &str, kind: &str) -> Result<(), Refusal> {
        let [own, held] = [self, other].map(|unit| unit.identity.member("namespace").ok());
        let shared = [
            ("serial", one_drive(kind, &self.serial, &other.serial)),
            ("namespace", own.is_some() && own == held),
            ("owner processor", self.cpu == other.cpu),
        ];
        if let Some((what, _)) = shared.iter().find(|(_, one)| *one) {
            let why = format!("its {what} is that of the unit {named}");
            return Err(refusal("doubled", why));
        }
        Ok(())
    }
}

fn directory(path: &Path) -> io::Result<File> {
    let mut options = File::options();
    let options = options.read(true).custom_flags(libc::O_DIRECTORY);
    options.open(path)
}

/// `build` is the commit and the executable's SHA-256.
pub(super) fn run_record(
    state: &Path,
    (run, cycle): (&str, u64),
    build: [&str; 2],
) -> Result<Members, Refusal> {
    let dir = directory(state).map_err(|error| format!("{state:?}: {error}"))?;
    let (_, record) = Members::read(&dir, RECORD)?;
    record.of_run(run, cycle, build).map(|()| record)
}

pub(super) fn read(call: &Call) -> Result<Vec<Unit>, Refusal> {
    let (asked, workload, _) = call;
    let (named, owners) = (asked.units.len(), asked.owners);
    if owners == 0 || named as u64 != owners {
        return Err(format!("the call names {named} units and {owners} owners").into());
    }
    let mut units: Vec<Unit> = Vec::new();
    for (path, serial) in &asked.units {
        let unit = || {
            let dir = directory(path).and_then(|dir| Ok((dir.metadata()?, dir)));
            let (meta, dir) = dir.map_err(|error| format!("{path:?}: {error}"))?;
            let place = (meta.dev(), meta.ino());
            if let Some(at) = units.iter().position(|other| other.place == place) {
                let why = format!("its directory is that of the unit {}", asked.units[at].1);
                return Err(refusal("doubled", why));
            }
            let unit = Unit::read(dir, place, serial, call)?;
            for (other, (_, named)) in units.iter().zip(&asked.units) {
                unit.distinct(other, named, workload.kind())?;
            }
            let (first, named) = (units.first().unwrap_or(&unit), &asked.units[0].1);
            let differs = |key: &&str| unit.compared(key) != first.compared(key);
            if let Some(key) = ALIKE.split(' ').find(differs) {
                let why = format!("it differs from the unit {named} in {key}");
                return Err(refusal("unlike", why));
            }
            Ok(unit)
        };
        units.push(unit().map_err(|refusal: Refusal| refusal.of(serial))?);
    }
    Ok(units)
}
