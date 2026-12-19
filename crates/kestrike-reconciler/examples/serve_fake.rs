//! `serve_fake <configuration file> <ticks>` loads the configuration with `config::load`, then calls `run::serve`
//! with an in-memory table and empty zone listings. The table holds the record of shard 1, owned by host 11. The
//! volume listing of tick `ticks + 1` raises SIGTERM, and the run exits 0 after that tick's status. The exit code
//! is the service's, or 2 for a refused configuration. `SERVE_FAKE_LISTING_MS` makes each volume listing take that
//! many milliseconds.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::num::{NonZeroU16, NonZeroU32};
use std::path::PathBuf;
use std::process::ExitCode;
use std::rc::Rc;

use kestrike::failover::attachments::Unlisted;
use kestrike::failover::records::{Host, Namespace, Reach, Record, ShardRecord, VolumeId};
use kestrike::failover::standbys::Zone;
use kestrike::failover::zone_loop::evidence::Instance;
use kestrike::failover::zone_loop::sources::{InstanceSource, ListedVolume, VolumeSource};
use kestrike::net::ownership::{Shard, ShardGeneration};
use kestrike::storage::store::dynamo::{Exchange, Fault};
use kestrike::storage::store::{Item, Version, Write};
use kestrike_reconciler::{cli, config, run, signal};

const NAMESPACE: Namespace = Namespace::new([7; 16]).unwrap();

#[derive(Default)]
struct Counts {
    gets: usize,
    puts: usize,
    listings: usize,
}

type Log = Rc<RefCell<Counts>>;

struct Table {
    log: Log,
    items: BTreeMap<String, Item>,
}

impl Exchange for Table {
    fn get(&mut self, key: &str) -> Result<Option<Item>, Fault> {
        self.log.borrow_mut().gets += 1;
        Ok(self.items.get(key).cloned())
    }

    fn write(&mut self, _: &str, _: &Write) -> Result<Version, Fault> {
        self.log.borrow_mut().puts += 1;
        Err(Fault::Transport)
    }

    fn namespace(&self) -> Namespace {
        NAMESPACE
    }
}

struct Instances;

impl InstanceSource for Instances {
    fn instances(&mut self, _: Zone) -> Result<Vec<Instance>, Unlisted> {
        Ok(Vec::new())
    }
}

struct Volumes {
    log: Log,
    ticks: usize,
    delay: std::time::Duration,
}

impl VolumeSource for Volumes {
    fn volumes(&mut self, _: Zone) -> Result<Vec<ListedVolume>, Unlisted> {
        let mut log = self.log.borrow_mut();
        log.listings += 1;
        std::thread::sleep(self.delay);
        if log.listings > self.ticks {
            // SAFETY: `run::serve` installed the handler of SIGTERM before its first tick.
            unsafe { libc::raise(libc::SIGTERM) };
        }
        Ok(Vec::new())
    }
}

fn shard_record() -> ShardRecord {
    ShardRecord {
        shard: Shard::new(1).unwrap(),
        generation: ShardGeneration::new(1).unwrap(),
        active: VolumeId::new("vol-0a").unwrap(),
        owner: Host::new(11).unwrap(),
        attempts: 1,
        spare: None,
        checkpoint: None,
        cut: 0,
        pages: NonZeroU16::new(1).unwrap(),
        page_cap: NonZeroU32::new(4096).unwrap(),
        namespace: NAMESPACE,
        ancestry: Default::default(),
        standby: None,
        reach: Reach::Shared,
        label: None,
        binding: None,
    }
}

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let (Some(path), Some(ticks)) = (args.next(), args.next()) else {
        eprintln!("usage: serve_fake <configuration file> <ticks>");
        return ExitCode::from(2);
    };
    let path = PathBuf::from(path);
    let ticks: usize = ticks
        .to_str()
        .and_then(|text| text.parse().ok())
        .unwrap_or(1);
    let service = match config::load(&path) {
        Ok(service) => service,
        Err(error) => {
            cli::report(format_args!("{}: {error}", path.display()));
            return ExitCode::from(cli::EXIT_CONFIG);
        }
    };
    let delay = std::env::var("SERVE_FAKE_LISTING_MS")
        .ok()
        .and_then(|text| text.parse().ok())
        .map_or(std::time::Duration::ZERO, std::time::Duration::from_millis);
    let log = Log::default();
    let mut table = Table {
        log: log.clone(),
        items: BTreeMap::new(),
    };
    let record = Item {
        version: Version::FIRST,
        value: shard_record().encode(),
    };
    table.items.insert("shard#1".to_owned(), record);
    let volumes = Volumes {
        log: log.clone(),
        ticks,
        delay,
    };
    let exit = run::serve(&service, || Ok(table), Instances, volumes, signal::boot_us);
    if !matches!(exit, run::Exit::Stopped) {
        cli::report(format_args!("{exit}"));
    }
    let counts = log.borrow();
    eprintln!(
        "calls: gets={} puts={} listings={}",
        counts.gets, counts.puts, counts.listings
    );
    ExitCode::from(exit.code())
}
