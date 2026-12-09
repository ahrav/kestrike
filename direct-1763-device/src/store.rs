//! Versioned shard records under the volume owner lock. Each run writes to a fresh generation
//! directory and preserves prior generations.

use std::cell::Cell;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Write as _};
use std::num::{NonZeroU16, NonZeroU32};
use std::os::unix::fs::{DirBuilderExt, FileExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use kestrike::failover::records::{Ancestry, Host, Namespace, Reach, ShardRecord, VolumeId};
use kestrike::net::ownership::{Shard, ShardGeneration};
use kestrike::storage::store::{
    Client, FileLog, ITEM_LIMIT, Item, Key, Outcome, Read, Refusal, Store, Unavailable, Version,
    Watermark, WatermarkLog, Write,
};
use sha2::{Digest, Sha256};

const HEAD: usize = 8 + 4 + 32;
const SECOND: u64 = (HEAD + ITEM_LIMIT).next_multiple_of(64 << 10) as u64;

pub(crate) struct LocalStore<'a> {
    dir: PathBuf,
    namespace: Namespace,
    owner: u32,
    calls: &'a Cell<u64>,
}

pub(crate) type LocalClient<'a> = Client<LocalStore<'a>, FileLog>;

fn private_directory(path: &Path, owner: u32) -> io::Result<()> {
    let info = fs::symlink_metadata(path)?;
    if !info.is_dir() || info.uid() != owner || info.mode() & 0o777 != 0o700 {
        return Err(io::Error::other(
            "store directory must be private to the owner",
        ));
    }
    Ok(())
}

pub(crate) fn start<'a>(
    state: &Path,
    scope: &str,
    active: VolumeId,
    calls: &'a Cell<u64>,
) -> Result<(LocalClient<'a>, Read<ShardRecord>, PathBuf), String> {
    // SAFETY: geteuid reads the process identity and takes no arguments.
    let owner = unsafe { libc::geteuid() };
    private_directory(state, owner).map_err(show)?;
    let root = state.join("direct-store");
    match DirBuilder::new().mode(0o700).create(&root) {
        Ok(()) => File::open(state)
            .and_then(|file| file.sync_all())
            .map_err(show)?,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(show(error)),
    }
    private_directory(&root, owner).map_err(show)?;
    let mut latest = 0;
    for entry in fs::read_dir(&root).map_err(show)? {
        let entry = entry.map_err(show)?;
        let name = entry.file_name();
        let generation = name
            .to_str()
            .and_then(|text| text.split_once('-'))
            .and_then(|(generation, _)| generation.parse::<u32>().ok())
            .ok_or("malformed lifetime directory")?;
        private_directory(&entry.path(), owner).map_err(show)?;
        latest = latest.max(generation);
    }
    let generation = latest.checked_add(1).ok_or("generation exhausted")?;
    let name = format!("{generation:010}-{scope}");
    let dir = root.join(&name);
    DirBuilder::new().mode(0o700).create(&dir).map_err(show)?;
    File::open(root)
        .and_then(|file| file.sync_all())
        .map_err(show)?;
    let hash = Sha256::new()
        .chain_update(active.as_str())
        .chain_update(name)
        .finalize();
    let namespace = Namespace::new(hash[..16].try_into().unwrap()).ok_or("zero namespace")?;
    let store = LocalStore {
        dir: dir.clone(),
        namespace,
        owner,
        calls,
    };
    let mut log = FileLog::new(dir.join("watermark")).map_err(show)?;
    log.record(&Watermark::default()).map_err(show)?;
    let mut client = Client::open(store, log).map_err(show)?;
    let read = client
        .create_shard(ShardRecord {
            shard: Shard::new(1).unwrap(),
            generation: ShardGeneration::new(generation.into()).unwrap(),
            active,
            owner: Host::new(1).unwrap(),
            attempts: 0,
            spare: None,
            checkpoint: None,
            cut: 0,
            pages: NonZeroU16::MIN,
            page_cap: NonZeroU32::MIN,
            namespace,
            ancestry: Ancestry::default(),
            standby: None,
            reach: Reach::Shared,
            label: None,
            binding: None,
        })
        .map_err(show)?;
    Ok((client, read, dir))
}

fn show(error: impl std::fmt::Debug) -> String {
    format!("lifetime store: {error:?}")
}

impl LocalStore<'_> {
    fn path(&self, key: &Key) -> PathBuf {
        self.dir.join(match key {
            Key::Shard(shard) => format!("shard-{}", shard.get()),
            Key::Volume(volume) => format!("volume-{}", volume.as_str()),
            Key::Page(shard, page) => format!("page-{}-{page}", shard.get()),
            Key::Standbys(zone) => format!("standbys-{}", zone.0),
            Key::Replacement(shard) => format!("replacement-{}", shard.get()),
        })
    }

    fn open(&self, path: &Path, write: bool) -> io::Result<Option<File>> {
        let file = match OpenOptions::new()
            .read(true)
            .write(write)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
        {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let info = file.metadata()?;
        if !info.is_file()
            || info.uid() != self.owner
            || info.mode() & 0o777 != 0o600
            || info.len() > SECOND + (HEAD + ITEM_LIMIT) as u64
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(Some(file))
    }

    fn count(&self) {
        self.calls.set(self.calls.get().saturating_add(1));
    }
}

fn digest(at: u64, item: &Item) -> [u8; 32] {
    Sha256::new()
        .chain_update(at.to_be_bytes())
        .chain_update(item.version.get().to_be_bytes())
        .chain_update((item.value.len() as u32).to_be_bytes())
        .chain_update(&item.value)
        .finalize()
        .into()
}

fn encode(at: u64, item: &Item) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(HEAD + item.value.len());
    bytes.extend(item.version.get().to_be_bytes());
    bytes.extend((item.value.len() as u32).to_be_bytes());
    bytes.extend(digest(at, item));
    bytes.extend(&item.value);
    bytes
}

fn read_at(file: &File, bytes: &mut [u8], offset: u64) -> io::Result<bool> {
    match file.read_exact_at(bytes, offset) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => Ok(false),
        Err(error) => Err(error),
    }
}

fn read_slot(file: &File, at: u64) -> io::Result<Option<Item>> {
    let mut header = [0; HEAD];
    if !read_at(file, &mut header, at)? {
        return Ok(None);
    }
    let size = u32::from_be_bytes(header[8..12].try_into().unwrap()) as usize;
    let Some(version) = Version::new(u64::from_be_bytes(header[..8].try_into().unwrap()))
        .filter(|_| size <= ITEM_LIMIT)
    else {
        return Ok(None);
    };
    let mut item = Item {
        version,
        value: vec![0; size],
    };
    Ok(
        (read_at(file, &mut item.value, at + HEAD as u64)? && digest(at, &item) == header[12..])
            .then_some(item),
    )
}

fn current(file: &File) -> io::Result<(u64, Item)> {
    file.sync_data()?;
    match (read_slot(file, 0)?, read_slot(file, SECOND)?) {
        (Some(a), Some(b)) if a.version == b.version => Err(io::ErrorKind::InvalidData.into()),
        (Some(a), Some(b)) if b.version > a.version => Ok((SECOND, b)),
        (Some(a), _) => Ok((0, a)),
        (_, Some(b)) => Ok((SECOND, b)),
        _ => Err(io::ErrorKind::InvalidData.into()),
    }
}

fn create(path: &Path, item: &Item) -> io::Result<()> {
    let dir = path.parent().expect("a record is in its store directory");
    let pending = path.with_extension("pending");
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&pending)?;
    file.write_all(&encode(0, item))?;
    file.sync_all()?;
    fs::rename(pending, path)?;
    File::open(dir)?.sync_all()
}

impl Store for LocalStore<'_> {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.count();
        let loaded = self.open(&self.path(key), false).and_then(|file| {
            file.map(|file| current(&file).map(|(_, item)| item))
                .transpose()
        });
        loaded.map_err(|error| {
            eprintln!("local store read: {error}");
            Unavailable
        })
    }

    fn namespace(&self) -> Namespace {
        self.count();
        self.namespace
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.count();
        let path = self.path(key);
        let loaded = self.open(&path, true).and_then(|file| {
            file.map(|file| current(&file).map(|(at, item)| (file, at, item)))
                .transpose()
        });
        let held = match loaded {
            Ok(held) => held,
            Err(error) => {
                eprintln!("local store before write: {error}");
                return Outcome::NotCommitted(Refusal::Rejected);
            }
        };
        let result = match (write, held) {
            (Write::Create(value) | Write::Exact { value, .. }, _) if value.len() > ITEM_LIMIT => {
                return Outcome::NotCommitted(Refusal::Rejected);
            }
            (Write::Create(value), None) => {
                let item = Item {
                    version: Version::FIRST,
                    value: value.clone(),
                };
                create(&path, &item).map(|()| item.version)
            }
            (Write::Exact { expect, value }, Some((file, at, prior)))
                if *expect == prior.version =>
            {
                let Some(version) = expect.next() else {
                    return Outcome::NotCommitted(Refusal::Rejected);
                };
                let target = if at == 0 { SECOND } else { 0 };
                let item = Item {
                    version,
                    value: value.clone(),
                };
                file.write_all_at(&encode(target, &item), target)
                    .and_then(|()| file.sync_data())
                    .map(|()| version)
            }
            _ => return Outcome::NotCommitted(Refusal::Condition),
        };
        match result {
            Ok(version) => Outcome::Committed(version),
            Err(error) => {
                eprintln!("local store write outcome unknown: {error}");
                Outcome::Unknown
            }
        }
    }
}
