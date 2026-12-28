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
use crate::measure::workload::Shape;
use crate::measure::{input, sha256};
use crate::text::Text;
use crate::tools::measure_pair::object;
use crate::verify_receipts::open_at;

const RECORD: &str = "cell-record";
const IDENTITY: &str = "cell-identity";
const FORM: u64 = 1;
const ALIKE: &str = "phases class seed tools_sha256 shape clock compare journal";
const CLASSES: [&str; 4] = ["baseline", "noise", "characterization", "candidate"];
const PATTERN_BYTES: u128 = 1 << 26;
const TEXT_MAX_BYTES: u64 = 1 << 20;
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
    Refusal {
        word,
        serial: None,
        why: why.into(),
    }
}

pub(super) struct Host {
    pub(super) product: Option<String>,
    pub(super) boot_id: String,
    booted_s: i64,
    pub(super) now_us: u64,
}

pub(super) fn in_host_time(namespaces: &Path) -> io::Result<bool> {
    let (time, uts) = (namespaces.join("time"), namespaces.join("uts"));
    match time.symlink_metadata() {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            uts.symlink_metadata().map(|_| true)
        }
        _ => Ok(time.metadata()?.ino() == HOST_TIME_INO),
    }
}

pub(super) fn host() -> Result<Host, String> {
    let host_time = in_host_time(Path::new("/proc/self/ns"));
    if !host_time.map_err(|error| format!("the time namespace is not read: {error}"))? {
        return Err("this command is in another time namespace than the host's".to_owned());
    }
    let plain = |text: Option<Text>| text.and_then(|text| text.to_str().map(str::to_owned));
    let boot_id = plain(hardware_host::boot_id(Path::new(BOOT_ID)));
    let product = plain(hardware_host::read(Path::new(PRODUCT)));
    let stat = plain(hardware_host::read(Path::new("/proc/stat"))).unwrap_or_default();
    let mut lines = stat.lines();
    let booted_s = lines.find_map(|line| line.strip_prefix("btime ")?.parse().ok());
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

pub(super) struct Members(&'static str, Vec<(String, Value)>);

impl Members {
    fn read(dir: &File, file: &'static str) -> Result<(Metadata, Members), String> {
        let (meta, bytes) = opened(dir, file, TEXT_MAX_BYTES)?;
        match reader::parse(&bytes) {
            Ok(Value::Object(held)) => Ok((meta, Members(file, held))),
            Ok(_) => Err(format!("{file} holds no JSON object")),
            Err(fault) => Err(format!("{file}: {fault}")),
        }
    }

    fn member(&self, key: &str) -> Result<&Value, String> {
        let mut held = self.1.iter().filter(|(name, _)| name == key);
        let value = held.next().map(|(_, value)| value);
        value.ok_or_else(|| format!("{} lacks the member {key}", self.0))
    }

    fn other(&self, key: &str, form: &str) -> String {
        format!("{} holds no {form} as the member {key}", self.0)
    }

    fn text(&self, key: &str, form: &str, held: fn(&str) -> bool) -> Result<&str, String> {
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

    fn object(&self, key: &str) -> Result<Option<Members>, String> {
        match self.member(key)? {
            Value::Null => Ok(None),
            Value::Object(held) => Ok(Some(Members(self.0, held.clone()))),
            _ => Err(self.other(key, "object")),
        }
    }

    pub(super) fn holds(&self, key: &str, taken: Value, word: &'static str) -> Result<(), Refusal> {
        let found = self.member(key)?;
        if std::mem::discriminant(found) != std::mem::discriminant(&taken) {
            return Err(self.other(key, "value of the known form").into());
        }
        let (file, stated, takes) = (self.0, shown(found), shown(&taken));
        let why = format!("{file} reads {key} {stated} and not {takes}");
        (*found == taken).then_some(()).ok_or(refusal(word, why))
    }

    fn shaped(&mut self) -> Result<(), String> {
        let Some(mut shape) = self.object("shape")? else {
            return Ok(());
        };
        shape.text("sha256", "SHA-256", sha256::is_hex)?;
        shape.1.retain(|(name, _)| name != "sha256");
        shape.1.sort_by(|(one, _), (next, _)| one.cmp(next));
        let mut known = shape.1.clone();
        let joined = |value: &Value| matches!(value, Value::Integer(join) if *join >> 32 == 0);
        known.retain(|(name, value)| name != "write_join" || !joined(value));
        let read = Shape::read(shown(&Value::Object(known)).as_bytes());
        read.map_err(|why| format!("{} holds another form of shape: {why}", self.0))?;
        self.1.retain(|(name, _)| name != "shape");
        self.1.push(("shape".to_owned(), Value::Object(shape.1)));
        Ok(())
    }

    fn generator(&self, bound: u64) -> Result<(u128, [u128; 2]), Refusal> {
        let refused = |why: String| refusal("generator", format!("{} {why}", self.0));
        let generator = self.object("generator")?;
        let generator = generator.ok_or_else(|| refused("states no generator".to_owned()))?;
        let part = |key: &str| generator.number(key).map(u128::from);
        let (pattern, pattern_us) = (part("pattern_bytes")?, part("pattern_us")?);
        let (compared, hit_bytes) = (part("compared_bytes")?, part("hit_bytes")?);
        let (span_us, ppm) = (part("span_us")?, part("share_ppm")?);
        let (cost, whole) = (compared * pattern_us, PATTERN_BYTES * span_us);
        let share = cost.checked_div(whole);
        let share = share.map(|times| times * 1_000_000 + cost % whole * 1_000_000 / whole);
        let uncompared = (hit_bytes == 0) != (compared == 0);
        if pattern != PATTERN_BYTES || pattern_us == 0 || uncompared || share != Some(ppm) {
            let why = format!("states a generator's share of {ppm} that its members do not give");
            return Err(refused(why));
        }
        if ppm >= u128::from(bound) {
            let why = format!("states that the harness took {ppm} ppm of the owner's time");
            return Err(refused(format!("{why}, at or above the bound of {bound}")));
        }
        Ok((ppm, [span_us, hit_bytes]))
    }
}

pub(super) fn listed(items: impl Iterator<Item = String>) -> String {
    format!("[{}]", items.collect::<Vec<_>>().join(", "))
}

fn shown(value: &Value) -> String {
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

pub(super) fn drive_name(kind: &str, serial: &str) -> String {
    let digits = serial.strip_prefix("vol-").or(serial.strip_prefix("vol"));
    let hex = |digits: &&str| digits.bytes().all(|byte| byte.is_ascii_hexdigit());
    let digits = digits.filter(|digits| !digits.is_empty()).filter(hex);
    let volume = digits.filter(|_| matches!(kind, "ebs" | "hdd"));
    volume.map_or(serial.to_owned(), |digits| format!("vol{digits}"))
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
    pub(super) saturation: [u128; 2],
    pub(super) short: bool,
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
        record.holds("form", Value::Integer(FORM), "unlike")?;
        record.holds("run", text(&asked.run), "stale")?;
        record.holds("cycle", Value::Integer(asked.cycle), "stale")?;
        record.holds("commit", text(&asked.commit), "stale")?;
        record.holds("executable_sha256", text(&asked.executable), "stale")?;
        let (exit, mut failed) = (record.number("exit")?, String::new());
        for mark in "cut teardown unstopped release judge limit unsynced".split(' ') {
            match record.member(mark) {
                Err(_) if mark == "unsynced" => {}
                Ok(Value::Null) => {}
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
        if (measures == 0) != short {
            let why = "reads exit 0 with a count of judged lines that its phases do not give";
            return Err(format!("{RECORD} {why}: {measures}").into());
        }
        record.holds("workload_sha256", text(workload.sha256()), "unlike")?;
        record.holds("kind", text(workload.kind()), "unlike")?;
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
        let span = workload.volume_gib().saturating_mul(1 << 30);
        identity.holds("bytes", Value::Integer(span), "unlike")?;
        let node = |n: &str| !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric());
        identity.text("namespace", "name of letters and digits", node)?;
        let named = meta.mtime() >= booted;
        (identity.1).retain(|(name, _)| named || name != "namespace");
        record.shaped()?;
        record.text("class", "known class", |class| CLASSES.contains(&class))?;
        record.text("tools_sha256", "SHA-256", sha256::is_hex)?;
        record.number("seed")?;
        let given = |key: &str| record.member(key).unwrap_or(&Value::Null);
        let mut words = ["clock", "compare", "journal"].iter();
        let words = words.all(|key| matches!(given(key), Value::Null | Value::Text(_)));
        if !words || !matches!(given("shape_selected"), Value::Null | Value::Bool(_)) {
            let why = "holds another form of clock, compare, journal or shape_selected";
            return Err(format!("{RECORD} {why}").into());
        }
        if record.member("queue").is_ok()
            && let Some(queue) = record.object("queue")?
        {
            let (asked, held) = (queue.number("pairs_requested")?, queue.number("pairs")?);
            if asked != held {
                let why = format!("{RECORD} states {held} queue pairs where {asked} were asked");
                return Err(refusal("queue", why));
            }
            let counts = [("pairs_requested", asked), ("pairs", held)];
            let counts = counts.map(|(name, count)| (name.to_owned(), Value::Integer(count)));
            record.1.retain(|(name, _)| name != "queue");
            record
                .1
                .push(("queue".to_owned(), Value::Object(counts.into())));
        }
        let cpus = record.object("cpus")?;
        let cpus = cpus.ok_or(format!("{RECORD} names no owner processor"))?;
        Ok(Unit {
            dir,
            place,
            record,
            identity,
            serial: found,
            cpu: cpus.number("owner")?,
            generator_ppm,
            saturation,
            short,
        })
    }

    pub(super) fn stated(&self, key: &str) -> String {
        let of = match key {
            "serial" | "namespace" | "bytes" => &self.identity,
            _ => &self.record,
        };
        of.member(key).map_or("null".to_owned(), shown)
    }

    fn distinct(&self, other: &Unit, named: &str, kind: &str) -> Result<(), Refusal> {
        let namespace = |unit: &Unit| unit.identity.member("namespace").ok().map(shown);
        let namespace = namespace(self).filter(|name| namespace(other).as_ref() == Some(name));
        let shared = [
            ("serial", one_drive(kind, &self.serial, &other.serial)),
            ("namespace", namespace.is_some()),
            ("owner processor", self.cpu == other.cpu),
        ];
        if let Some((what, _)) = shared.iter().find(|(_, one)| *one) {
            let why = format!("its {what} is that of the unit {named}");
            return Err(refusal("doubled", why));
        }
        let differs = |key: &&str| self.stated(key) != other.stated(key);
        let differs = ALIKE.split(' ').find(differs);
        let why = differs.map(|key| format!("it differs from the unit {named} in {key}"));
        why.map_or(Ok(()), |why| Err(refusal("unlike", why)))
    }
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
            let mut options = File::options();
            let options = options.read(true).custom_flags(libc::O_DIRECTORY);
            let dir = options.open(path);
            let dir = dir.and_then(|dir| Ok((dir.metadata()?, dir)));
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
            Ok(unit)
        };
        let unit = unit().map_err(|refusal: Refusal| refusal.of(serial))?;
        units.push(unit);
    }
    Ok(units)
}
