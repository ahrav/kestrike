//! The settings file of a run: one line for each setting, a name, a space and its value, with no
//! default. It states the three paths of the run, every value of the hosted client's
//! configuration under the path of its field, the adapter's settings, and the owner's
//! composition as the run's order states it, which the program reads for the header alone.
//! One name may be absent: `page_command`, the absolute path of the command that answers the
//! driver's asks of the volume's statistics page. A run whose file holds no such line starts
//! no child and asks no page.
//!
//! Invariants owned by this module:
//!
//! - STATED SETTINGS: every setting read as a whole number is a member of the samples header
//!   under its name, and the file holds each name of this reader once and no other, but for
//!   `page_command`, which it holds once or not at all, so no
//!   judged reading rests on a setting its file does not state. A name that is missing, a name
//!   the reader does not know and a name that stands twice are each refused. `page_command`
//!   is a path and no number, so the header gains no member for it: the two groups of page
//!   lines in a run's file show that the run asked.
//! - NO BYTE OF THE FILE IN A SENTENCE: a refusal names a setting by this reader's own name
//!   for it, or a line by its number, and no byte of the file. So no sentence this reader
//!   hands to the error stream holds the credential, also where the credential stands under
//!   another name, in a name, or on a line joined to the line ahead of it. `mappings` is held
//!   here to the form that the client's start holds it to, an absolute path whose last
//!   component is `mappings`: the start's refusal of a value out of that form prints the
//!   value, so no such value leaves this reader.

use std::collections::BTreeMap;
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::time::Duration;

use kestrike::native::DmaPolicy;
use kestrike::native::hosted::{Config, Dataplane, KeyFunction, PrincipalKey, Slot, Supervision};
use kestrike::net::{Caps, ClientConfig, FetchConfig, UploadConfig};
use kestrike::storage::{HugepageSize, NodeMask, PoolKind, PoolSpec};

use super::adapter::Tuning;

/// The arena's pools that a hosted client reads, by the names the settings file gives them.
const POOLS: [(&str, PoolKind); 3] = [
    ("packet_receive", PoolKind::PacketReceive),
    ("packet_header", PoolKind::PacketHeader),
    ("read_response", PoolKind::ReadResponse),
];

/// The owner's composition as the run's order states it: its request slots, its share for one
/// peer, its two caps, its read size and its read buffer. The program starts no owner and
/// reads these for the header alone.
const OWNER: [&str; 6] = [
    "owner.request_slots",
    "owner.peer_share",
    "owner.metadata_cap",
    "owner.body_cap",
    "owner.read_bytes",
    "owner.read_buffer_bytes",
];

/// What a run reads of its settings file.
pub(crate) struct Settings {
    pub(crate) plan: PathBuf,
    pub(crate) tape: PathBuf,
    pub(crate) samples: PathBuf,
    /// The command that answers the driver's asks of the volume's statistics page, an
    /// absolute path, and `None` where the file names none.
    pub(crate) page_command: Option<PathBuf>,
    pub(crate) tuning: Tuning,
    /// The longest the program waits for the first active session, in microseconds.
    pub(crate) start_wait_us: u64,
    pub(crate) config: Config,
    /// Every setting read as a whole number, under its name.
    pub(crate) members: BTreeMap<String, u64>,
}

/// The lines of a settings file that no read has taken yet, each by its name with its number
/// and its value, and the whole numbers read so far.
struct Lines<'t> {
    values: BTreeMap<&'t str, (usize, &'t str)>,
    members: BTreeMap<String, u64>,
}

impl<'t> Lines<'t> {
    /// Takes the value of `name`.
    fn text(&mut self, name: &str) -> Result<&'t str, String> {
        let line = self.values.remove(name);
        let value = line.map(|(_, value)| value);
        value.ok_or_else(|| format!("the settings file names no {name}"))
    }

    /// Takes the value of `name` as a whole number in its own digits, at the width of `T`, and
    /// keeps it as a member.
    fn number<T: TryFrom<u64>>(&mut self, name: &str) -> Result<T, String> {
        let text = self.text(name)?;
        let digits = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
        let whole = digits.then(|| text.parse::<u64>().ok()).flatten();
        let whole = whole.ok_or_else(|| format!("{name} is no whole number"))?;
        self.members.insert(name.to_owned(), whole);
        T::try_from(whole).map_err(|_| format!("{name} is outside its width"))
    }

    /// Takes the value of `name` as `read` gives it.
    fn read<T>(&mut self, name: &str, read: impl Fn(&str) -> Option<T>) -> Result<T, String> {
        let text = self.text(name)?;
        read(text).ok_or_else(|| format!("{name} is out of its form"))
    }
}

/// A credential as 64 lowercase hexadecimal digits.
fn key(text: &str) -> Option<PrincipalKey> {
    let digit = |byte: u8| {
        char::from(byte)
            .to_digit(16)
            .filter(|_| !byte.is_ascii_uppercase())
    };
    let (pairs, rest) = text.as_bytes().as_chunks::<2>();
    let mut bytes = [0; 32];
    if pairs.len() != bytes.len() || !rest.is_empty() {
        return None;
    }
    for (byte, [high, low]) in bytes.iter_mut().zip(pairs) {
        *byte = u8::try_from(digit(*high)? * 16 + digit(*low)?).ok()?;
    }
    Some(PrincipalKey::from_bytes(bytes))
}

/// A peer as `<IPv4>:<port>`.
fn peer(text: &str) -> Option<(Ipv4Addr, u16)> {
    let (address, port) = text.split_once(':')?;
    Some((address.parse().ok()?, port.parse().ok()?))
}

/// A set of memory nodes as their numbers with a comma between two.
fn nodes(text: &str) -> Option<NodeMask> {
    let nodes: Option<Vec<usize>> = text.split(',').map(|node| node.parse().ok()).collect();
    NodeMask::from_nodes(&nodes?)
}

/// The path of the client's mappings: an absolute path whose last component is `mappings`, as
/// the library's `soak::names_mappings` reads it.
fn mappings(text: &str) -> Option<PathBuf> {
    let path = PathBuf::from(text);
    (path.is_absolute() && kestrike::soak::names_mappings(&path)).then_some(path)
}

impl Settings {
    /// Reads the text of a settings file.
    ///
    /// # Errors
    ///
    /// A sentence that names, by its number, the first line that is no name, a space and a
    /// value or whose name a line above it holds; or the first name of this reader's order
    /// that the file lacks or whose value is out of its form, a `mappings` that is no absolute
    /// path of a file named `mappings` and a `page_command` that is no
    /// absolute path among them; or, by its number, the first
    /// line whose name the reader does not know.
    pub(crate) fn read(text: &str) -> Result<Settings, String> {
        let mut values = BTreeMap::new();
        for (at, line) in (1..).zip(text.lines()) {
            let pair = line.split_once(' ');
            let (name, value) = pair.ok_or_else(|| format!("line {at} holds no value"))?;
            if values.insert(name, (at, value)).is_some() {
                return Err(format!(
                    "line {at} names a setting that a line above it names"
                ));
            }
        }
        let members = BTreeMap::new();
        let mut lines = Lines { values, members };
        let (plan, tape, samples) = (
            PathBuf::from(lines.text("plan")?),
            PathBuf::from(lines.text("tape")?),
            PathBuf::from(lines.text("samples")?),
        );
        let tuning = Tuning {
            slots: lines.number("adapter_slots")?,
            get_wait_us: lines.number("get_wait_us")?,
            put_wait_us: lines.number("put_wait_us")?,
            put_ttl_ms: lines.number("put_ttl_ms")?,
            pause_us: lines.number("pause_us")?,
            port_wait_us: lines.number("port_wait_us")?,
        };
        let start_wait_us = lines.number("start_wait_us")?;
        let mut pools = Vec::new();
        for (name, kind) in POOLS {
            pools.push(PoolSpec {
                kind,
                count: lines.number(&format!("dataplane.pools.{name}.count"))?,
                buffer_len: lines.number(&format!("dataplane.pools.{name}.bytes"))?,
            });
        }
        let page: usize = lines.number("dataplane.page_bytes")?;
        let sizes = [HugepageSize::TwoMiB, HugepageSize::OneGiB];
        let page = sizes.into_iter().find(|size| size.bytes() == page);
        let page = page.ok_or("dataplane.page_bytes is no hugepage size")?;
        let allow_no_iommu = match lines.number::<u8>("dataplane.dma.allow_no_iommu")? {
            0 => false,
            1 => true,
            _ => return Err("dataplane.dma.allow_no_iommu is neither 0 nor 1".to_owned()),
        };
        let dataplane = Dataplane {
            pools,
            page,
            nodes: lines.read("dataplane.nodes", nodes)?,
            reserve: lines.number("dataplane.reserve")?,
            descriptors: lines.number("dataplane.descriptors")?,
            batch: lines.number("dataplane.batch")?,
            port: lines.number("dataplane.port")?,
            hugepage_dir: PathBuf::from(lines.text("dataplane.hugepage_dir")?),
            dma: DmaPolicy { allow_no_iommu },
            recovery: Duration::from_millis(lines.number("dataplane.recovery_ms")?),
            teardown: Duration::from_millis(lines.number("dataplane.teardown_ms")?),
            peers: vec![lines.read("dataplane.peers", peer)?],
            engine_bytes: lines.number("dataplane.engine_bytes")?,
        };
        let principal = lines.number("principal")?;
        let client = ClientConfig {
            endpoint: lines.number("clients.endpoint")?,
            principal,
            caps: Caps {
                slots: lines.number("clients.caps.slots")?,
                window: lines.number("clients.caps.window")?,
            },
            fetch: FetchConfig {
                retry_us: lines.number("clients.fetch.retry_us")?,
                attempts: lines.number("clients.fetch.attempts")?,
                window: lines.number("clients.fetch.window")?,
                boxes: lines.number("clients.fetch.boxes")?,
            },
            upload: UploadConfig {
                retry_us: lines.number("clients.upload.retry_us")?,
                attempts: lines.number("clients.upload.attempts")?,
            },
            bootstrap_retry_us: lines.number("clients.bootstrap_retry_us")?,
            bootstrap_attempts: lines.number("clients.bootstrap_attempts")?,
            batch: lines.number("clients.batch")?,
        };
        // The runtime serves one owner endpoint: one peer, one client, and one slot that holds
        // endpoint 0 alone, whose shard the file declares.
        let slot = Slot {
            shard: lines.number("slots.shard")?,
            endpoints: vec![0],
        };
        let config = Config {
            dataplane,
            mappings: lines.read("mappings", mappings)?,
            principal,
            key: lines.read("key", key)?,
            key_epoch: lines.number("key_epoch")?,
            clients: vec![client],
            slots: vec![slot],
            // The closed set of key functions has one member, and over the runtime's one slot
            // every member places every key in that slot: the file states no setting for it.
            key_function: KeyFunction::KeyNumber,
            entries: lines.number("entries")?,
            metadata_cap: lines.number("metadata_cap")?,
            body_cap: lines.number("body_cap")?,
            idle_sleep_us: lines.number("idle_sleep_us")?,
            backoff_ceiling_us: lines.number("backoff_ceiling_us")?,
            silence_floor_us: lines.number("silence_floor_us")?,
            // The file states no controller's channel, so no setting for it: the runtime asks
            // the parking supervisor, the value of a service that names no controller.
            supervisor: Supervision::Parking,
        };
        for name in OWNER {
            lines.number::<u64>(name)?;
        }
        // The one name that a file may leave out.
        let page_command = match lines.values.remove("page_command") {
            None => None,
            Some((_, path)) if path.starts_with('/') => Some(PathBuf::from(path)),
            Some(_) => return Err("page_command is out of its form".to_owned()),
        };
        match lines.values.values().map(|(at, _)| *at).min() {
            Some(at) => Err(format!("line {at} names no setting")),
            None => Ok(Settings {
                plan,
                tape,
                samples,
                page_command,
                tuning,
                start_wait_us,
                config,
                members: lines.members,
            }),
        }
    }
}
