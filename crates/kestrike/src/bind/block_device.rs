//! A mount over a sysfs entry redirects reads to the mounted file.

use std::fs;
use std::path::Path;

use super::host::Host;
use super::identity::Mounts;
use super::kind::is_serial;

const NUMBER_BYTES: u64 = 32;
const SERIAL_BYTES: u64 = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Whole,
    Partition,
}

pub type Shown = (Result<Part, &'static str>, Result<String, &'static str>);

fn canonical(text: &str) -> Option<u32> {
    let digits = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    (digits && (text == "0" || !text.starts_with('0')))
        .then(|| text.parse().ok())
        .flatten()
}

fn numbered<'n>(name: &'n str, prefix: &str) -> Option<&'n str> {
    let digits = name.strip_prefix(prefix)?;
    let end = digits
        .find(|digit: char| !digit.is_ascii_digit())
        .unwrap_or(digits.len());
    (end > 0).then(|| &name[..prefix.len() + end])
}

impl Host {
    pub fn block_device(&self, number: (u32, u32)) -> Shown {
        match self.placed_block(number) {
            Ok(shown) => shown,
            Err(cause) => (Err(cause), Err(cause)),
        }
    }

    fn placed_block(&self, number: (u32, u32)) -> Result<Shown, &'static str> {
        let table = "the mount table that judges sysfs is unreadable";
        let text = self.mount_table().map_err(|_| table)?;
        let mounts = Mounts::of(&text, self).map_err(|_| table)?;
        let shown = |entry: &Path| self.shown(&mounts, entry).ok().map(Path::to_owned);
        let read = |entry: &Path, limit: u64| Self::read_within(&shown(entry)?, limit);

        let unnamed = "no sysfs entry names the device number";
        let link = self
            .sys
            .join("dev/block")
            .join(format!("{}:{}", number.0, number.1));
        let node = shown(&link)
            .and_then(|link| fs::canonicalize(link).ok())
            .ok_or(unnamed)?;
        let name = node
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or(unnamed)?;
        let block = self.sys.join("class/block").join(name);
        let stated = read(&block.join("dev"), NUMBER_BYTES);
        let stated = stated
            .as_deref()
            .and_then(|stated| stated.split_once(':'))
            .and_then(|(major, minor)| Some((canonical(major)?, canonical(minor)?)));
        if stated != Some(number) {
            return Err("the sysfs entry of the device's name states another device number");
        }

        let foreign = "the device is no namespace of a controller that class/nvme lists";
        let controller = numbered(name, "nvme").ok_or(foreign)?;
        let namespace = numbered(name, &format!("{controller}n")).ok_or(foreign)?;
        let part = if name == namespace {
            Part::Whole
        } else {
            let place = numbered(name, &format!("{namespace}p")).filter(|place| *place == name);
            let marked = read(&block.join("partition"), NUMBER_BYTES);
            let marked = marked.as_deref().and_then(canonical).filter(|at| *at > 0);
            place.and(marked).ok_or(foreign)?;
            Part::Partition
        };
        let class = self.sys.join("class/nvme").join(controller);
        let listed = shown(&class)
            .and_then(|class| fs::read_dir(class).ok())
            .and_then(|entries| {
                entries
                    .map(|entry| entry.ok()?.file_name().into_string().ok())
                    .collect::<Option<Vec<String>>>()
            })
            .ok_or(foreign)?;
        let prefix = format!("{controller}n");
        let namespaces: Vec<&String> = listed
            .iter()
            .filter(|entry| numbered(entry, &prefix) == Some(entry.as_str()))
            .collect();
        if !namespaces.iter().any(|listed| *listed == namespace) {
            return Err(foreign);
        }
        if namespaces.len() != 1 {
            return Ok((
                Ok(part),
                Err(
                    "the controller holds more than one namespace, and a serial names the controller",
                ),
            ));
        }
        let field = |controller: &Path| {
            let serial = shown(&controller.join("serial"))?;
            let mut field = Self::bounded(Self::regular(&serial).ok()?, SERIAL_BYTES)?;
            if field.ends_with('\n') {
                field.pop();
            }
            field.truncate(field.trim_end_matches(' ').len());
            Some(field)
        };
        let Some(serial) = field(&class).filter(|serial| is_serial(serial)) else {
            let cause =
                "the controller's serial attribute is unreadable or outside a serial's form";
            return Ok((Ok(part), Err(cause)));
        };
        let all = self.sys.join("class/nvme");
        let others = shown(&all)
            .and_then(|all| fs::read_dir(all).ok())
            .and_then(|entries| {
                entries
                    .map(|entry| Some(entry.ok()?.file_name()))
                    .collect::<Option<Vec<_>>>()
            });
        let alone = others.and_then(|others| {
            others
                .iter()
                .filter(|other| other.to_str() != Some(controller))
                .map(|other| field(&all.join(other)))
                .collect::<Option<Vec<String>>>()
        });
        let serial = match alone {
            None => Err(
                "another controller's serial is unreadable, so the serial is not shown to be one controller's",
            ),
            Some(others) if others.contains(&serial) => {
                Err("another controller reports the same serial")
            }
            Some(_) => Ok(serial),
        };
        Ok((Ok(part), serial))
    }
}
