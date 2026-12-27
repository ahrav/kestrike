use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::command::Asked;
use crate::hardware_host::{self, BOOT_ID, Clocks, System};
use crate::measure::input;
use crate::measure::reader::{self, Value};
use crate::measure::tape::quoted;
use crate::measure::workload::{SHAPE_MEMBERS, Workload};
use crate::tools::measure_pair::object;

pub(super) const SAMPLES: &str = "cell-samples";
const RECORD: &str = "cell-record";
const IDENTITY: &str = "cell-identity";
const FORM: u64 = 1;
pub(super) const ALIKE: [&str; 6] = ["kind", "class", "seed", "tools_sha256", "shape", "bytes"];
const TEXT_MAX_BYTES: u64 = 1 << 20;
const PRODUCT: &str = "/sys/devices/virtual/dmi/id/product_name";

pub(super) struct Refusal {
    pub(super) word: &'static str,
    pub(super) serial: Option<String>,
    pub(super) why: String,
}

impl Refusal {
    pub(super) fn new(word: &'static str, why: String) -> Refusal {
        Refusal {
            word,
            serial: None,
            why,
        }
    }

    pub(super) fn of(self, serial: &str) -> Refusal {
        Refusal {
            serial: Some(serial.to_owned()),
            ..self
        }
    }
}

impl From<String> for Refusal {
    fn from(why: String) -> Refusal {
        Refusal::new("missing", why)
    }
}

pub(super) struct Host {
    pub(super) product: Option<String>,
    pub(super) boot_id: String,
    booted_s: i64,
    pub(super) now_us: u64,
}

impl Host {
    pub(super) fn read() -> Result<Host, String> {
        let text = |path: &str| {
            let text = hardware_host::read(Path::new(path))?;
            text.to_str().map(str::to_owned)
        };
        let boot_id = hardware_host::boot_id(Path::new(BOOT_ID));
        let boot_id = boot_id.and_then(|id| id.to_str().map(str::to_owned));
        let stat = text("/proc/stat").unwrap_or_default();
        let seconds = stat.lines().find_map(|line| line.strip_prefix("btime "));
        let seconds = seconds.and_then(|seconds| seconds.parse().ok());
        let now = System.monotonic_ns();
        let now = now.map_err(|error| format!("the monotonic clock is not read: {error}"))?;
        Ok(Host {
            product: text(PRODUCT).filter(|name| !name.is_empty()),
            boot_id: boot_id.ok_or(format!("{BOOT_ID} holds no boot ID"))?,
            booted_s: seconds.ok_or("/proc/stat holds no btime")?,
            now_us: now / 1_000,
        })
    }
}

struct Members {
    file: &'static str,
    held: Vec<(String, Value)>,
}

impl Members {
    fn member(&self, key: &str) -> Result<&Value, String> {
        let found = self.held.iter().find(|(name, _)| name == key);
        let lacks = || format!("{} lacks the member {key}", self.file);
        found.map(|(_, value)| value).ok_or_else(lacks)
    }

    fn other(&self, key: &str, form: &str) -> String {
        format!("{} holds no {form} as the member {key}", self.file)
    }

    fn text(&self, key: &str) -> Result<&str, String> {
        match self.member(key)? {
            Value::Text(text) => Ok(text),
            _ => Err(self.other(key, "text")),
        }
    }

    fn number(&self, key: &str) -> Result<u64, String> {
        match self.member(key)? {
            Value::Integer(number) => Ok(*number),
            _ => Err(self.other(key, "whole number")),
        }
    }

    fn object(&self, key: &str) -> Result<Option<Members>, String> {
        let file = self.file;
        match self.member(key)? {
            Value::Null => Ok(None),
            Value::Object(held) => Ok(Some(Members {
                file,
                held: held.clone(),
            })),
            _ => Err(self.other(key, "object")),
        }
    }

    fn opened(dir: &Path, file: &'static str) -> Result<(fs::Metadata, Members), Refusal> {
        let read = || -> io::Result<(fs::Metadata, Vec<u8>)> {
            let opened = input::open_regular(&dir.join(file))?;
            let meta = opened.metadata()?;
            if meta.len() > TEXT_MAX_BYTES {
                let longer = format!("the file is longer than {TEXT_MAX_BYTES} bytes");
                return Err(io::Error::other(longer));
            }
            let bytes = input::filled(opened, Vec::new(), meta.len())?;
            Ok((meta, bytes))
        };
        let (meta, bytes) = read().map_err(|error| format!("{file}: {error}"))?;
        match reader::parse(&bytes) {
            Ok(Value::Object(held)) => Ok((meta, Members { file, held })),
            Ok(_) => Err(format!("{file} holds no JSON object").into()),
            Err(fault) => Err(format!("{file}: {fault}").into()),
        }
    }

    fn holds(&self, key: &str, taken: Value, word: &'static str) -> Result<(), Refusal> {
        let found = self.member(key)?;
        if *found == taken {
            return Ok(());
        }
        let (file, found, taken) = (self.file, shown(found), shown(&taken));
        let why = format!("{file} reads {key} {found} where the judge takes {taken}");
        Err(Refusal::new(word, why))
    }

    fn passed(&self) -> Result<[(&'static str, String); 2], String> {
        let clock = match self.member("clock") {
            Err(_) | Ok(Value::Null) => "null".to_owned(),
            Ok(_) => quoted(self.text("clock")?),
        };
        let selected = match self.member("shape_selected") {
            Err(_) | Ok(Value::Null) => "null".to_owned(),
            Ok(Value::Bool(selected)) => selected.to_string(),
            Ok(_) => return Err(self.other("shape_selected", "boolean")),
        };
        Ok([("clock", clock), ("shape_selected", selected)])
    }

    fn shape(mut self) -> Result<String, String> {
        self.held.retain(|(name, _)| name != "sha256");
        self.held.sort_by(|(one, _), (next, _)| one.cmp(next));
        for key in SHAPE_MEMBERS {
            self.member(key)?;
        }
        let members = self.held.iter();
        let members = members.map(|(name, _)| Ok((name.clone(), self.number(name)?.to_string())));
        Ok(object(members.collect::<Result<Vec<_>, String>>()?))
    }
}

fn shown(value: &Value) -> String {
    match value {
        Value::Null => "null".to_owned(),
        Value::Integer(number) => number.to_string(),
        Value::Text(text) => quoted(text),
        _ => "a value of another form".to_owned(),
    }
}

fn normal(serial: &str) -> String {
    let digits = serial.strip_prefix("vol-");
    let digits = digits.or_else(|| serial.strip_prefix("vol"));
    let hex =
        |digits: &&str| !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_hexdigit());
    let volume = digits.filter(hex).map(|digits| format!("vol{digits}"));
    volume.unwrap_or_else(|| serial.to_owned())
}

pub(super) struct Unit {
    pub(super) dir: PathBuf,
    pub(super) serial: String,
    pub(super) namespace: String,
    pub(super) cpu: u64,
    pub(super) samples_sha256: String,
    pub(super) generator_ppm: u64,
    pub(super) passed: [(&'static str, String); 2],
    pub(super) alike: [(&'static str, String); 6],
}

impl Unit {
    fn read(
        (dir, serial): (&Path, &str),
        asked: &Asked,
        workload: &Workload,
        host: &Host,
    ) -> Result<Unit, Refusal> {
        let (meta, record) = Members::opened(dir, RECORD)?;
        if meta.mtime() < host.booted_s {
            let why = format!("{RECORD} was last modified ahead of this boot");
            return Err(Refusal::new("stale", why));
        }
        let text = |text: &str| Value::Text(text.to_owned());
        record.holds("form", Value::Integer(FORM), "unlike")?;
        record.holds("run", text(&asked.run), "stale")?;
        record.holds("cycle", Value::Integer(asked.cycle), "stale")?;
        record.holds("commit", text(&asked.commit), "stale")?;
        let exit = record.number("exit")?;
        if exit != 0 {
            let cut = shown(record.member("cut")?);
            return Err(format!("{RECORD} reads exit {exit} with the cut {cut}").into());
        }
        record.holds("executable_sha256", text(&asked.executable), "stale")?;
        if record.number("measures")? == 0 {
            return Err(format!("{RECORD} reads exit 0 with no judged line").into());
        }
        record.holds("workload_sha256", text(workload.sha256()), "unlike")?;
        record.holds("kind", text(workload.kind()), "unlike")?;
        let Some(generator) = record.object("generator")? else {
            let why = format!("{RECORD} states no share of the generator");
            return Err(Refusal::new("generator", why));
        };
        let (generator_ppm, bound) = (generator.number("share_ppm")?, asked.bound_ppm);
        if generator_ppm >= bound {
            let why = format!(
                "the harness's comparison of bytes held {generator_ppm} parts per million of the \
                 owner's time, at or above the bound of {bound}"
            );
            return Err(Refusal::new("generator", why));
        }
        let (_, identity) = Members::opened(dir, IDENTITY)?;
        identity.holds("form", Value::Integer(FORM), "unlike")?;
        identity.holds("run", text(&asked.run), "stale")?;
        identity.holds("cycle", Value::Integer(asked.cycle), "stale")?;
        let found = identity.text("serial")?;
        if normal(found) != normal(serial) {
            let why = format!("{IDENTITY} names the drive {}", quoted(found));
            return Err(Refusal::new("another-drive", why));
        }
        let shape = match record.object("shape")? {
            Some(shape) => shape.shape()?,
            None => "null".to_owned(),
        };
        let cpus = record.object("cpus")?;
        let cpus = cpus.ok_or(format!("{RECORD} names no owner processor"))?;
        Ok(Unit {
            dir: dir.to_owned(),
            serial: serial.to_owned(),
            namespace: identity.text("namespace")?.to_owned(),
            cpu: cpus.number("owner")?,
            samples_sha256: record.text("samples_sha256")?.to_owned(),
            generator_ppm,
            passed: record.passed()?,
            alike: [
                (ALIKE[0], quoted(workload.kind())),
                (ALIKE[1], quoted(record.text(ALIKE[1])?)),
                (ALIKE[2], record.number(ALIKE[2])?.to_string()),
                (ALIKE[3], quoted(record.text(ALIKE[3])?)),
                (ALIKE[4], shape),
                (ALIKE[5], identity.number(ALIKE[5])?.to_string()),
            ],
        })
    }
}

pub(super) fn read(asked: &Asked, workload: &Workload, host: &Host) -> Result<Vec<Unit>, Refusal> {
    let (named, owners) = (asked.units.len(), asked.owners);
    if named as u64 != owners {
        return Err(format!("the call names {named} units and {owners} owners").into());
    }
    let mut places: Vec<(u64, u64)> = Vec::new();
    for (dir, serial) in &asked.units {
        let unread = |error| Refusal::from(format!("{dir:?}: {error}")).of(serial);
        let meta = fs::metadata(dir).map_err(unread)?;
        let place = (meta.dev(), meta.ino());
        if let Some(at) = places.iter().position(|held| *held == place) {
            let why = format!("its directory is that of the unit {}", asked.units[at].1);
            return Err(Refusal::new("doubled", why).of(serial));
        }
        places.push(place);
    }
    let mut units: Vec<Unit> = Vec::new();
    for (dir, serial) in &asked.units {
        let unit = Unit::read((dir, serial), asked, workload, host);
        let unit = unit.map_err(|refusal| refusal.of(serial))?;
        for other in &units {
            let shared = [
                ("serial", normal(&unit.serial) == normal(&other.serial)),
                ("namespace", unit.namespace == other.namespace),
                ("owner processor", unit.cpu == other.cpu),
            ];
            if let Some((what, _)) = shared.iter().find(|(_, one)| *one) {
                let why = format!("its {what} is that of the unit {}", other.serial);
                return Err(Refusal::new("doubled", why).of(serial));
            }
        }
        if let Some(first) = units.first() {
            let mut pairs = unit.alike.iter().zip(&first.alike);
            if let Some(((key, _), _)) = pairs.find(|(one, other)| one != other) {
                let why = format!("it differs from the unit {} in {key}", first.serial);
                return Err(Refusal::new("unlike", why).of(serial));
            }
        }
        units.push(unit);
    }
    Ok(units)
}
