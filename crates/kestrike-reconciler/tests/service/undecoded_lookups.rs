use kestrike::failover::records::VolumeRecord;

use super::long_ticks::volume_record;
use super::*;

const TICKS: usize = 6;
const ORPHAN: &str = "vol-7f";
const EARLIER: [&str; 3] = ["vol-7c", "vol-7d", "vol-7e"];

struct Listing {
    lost: bool,
    orphans: Vec<&'static str>,
}

impl Refused for Listing {
    fn refused(&self) -> Option<String> {
        None
    }
}

impl VolumeSource for Listing {
    fn volumes(&mut self, _: Zone) -> Result<Vec<ListedVolume>, Unlisted> {
        let row = |volume: &str, state, status, instance: Option<u64>| ListedVolume {
            volume: VolumeId::new(volume).unwrap(),
            condition: VolumeCondition { state, status },
            attachments: (instance.iter())
                .map(|number| format!("i-{number:017x}"))
                .collect(),
            units: 64,
            layout: None,
        };
        let in_use = ListedVolumeState::InUse;
        let second = match self.lost {
            true => row(
                "vol-0b",
                ListedVolumeState::Error,
                VolumeStatus::Impaired,
                None,
            ),
            false => row("vol-0b", in_use, VolumeStatus::Ok, Some(12)),
        };
        let mut rows = vec![row("vol-0a", in_use, VolumeStatus::Ok, Some(11)), second];
        let orphan = |volume: &&str| row(volume, in_use, VolumeStatus::Impaired, Some(11));
        rows.extend(self.orphans.iter().map(orphan));
        Ok(rows)
    }
}

#[test]
fn child() {
    let Some(scratch) = child_of("undecoded_lookups::child") else {
        return;
    };
    let scenario = std::env::var(SCENARIO).unwrap();
    let service = config::load(&scratch.join("config.json")).unwrap();
    let item = |value: Vec<u8>| Item {
        version: Version::FIRST,
        value,
    };
    let mut items = BTreeMap::new();
    for (shard, volume, owner) in [(1, "vol-0a", 11), (2, "vol-0b", 12)] {
        let record = ShardRecord {
            shard: Shard::new(shard).unwrap(),
            active: VolumeId::new(volume).unwrap(),
            owner: Host::new(owner).unwrap(),
            ..shard_record()
        };
        items.insert(format!("shard#{shard}"), item(record.encode()));
        let record = volume_record(volume, shard);
        items.insert(format!("volume#{volume}"), item(record.encode()));
    }
    let orphans = match scenario.as_str() {
        "four" => EARLIER.into_iter().chain([ORPHAN]).collect(),
        _ => vec![ORPHAN],
    };
    for volume in &orphans {
        let orphan = VolumeRecord {
            shard: None,
            ..volume_record(volume, 1)
        };
        let mut orphan = orphan.encode();
        if scenario != "decodes" {
            orphan[4..6].copy_from_slice(&u16::MAX.to_be_bytes());
        }
        items.insert(format!("volume#{volume}"), item(orphan));
    }
    let table = FakeTable {
        log: Log::default(),
        items,
        once: Vec::new(),
        link: None,
        limit: false,
        faults: Vec::new(),
        lost: None,
    };
    let volumes = Listing {
        lost: scenario == "lost",
        orphans,
    };
    let instances = FakeInstances(Log::default(), false);
    let none = || None::<CallFaults>;
    let opener = || Ok((table, none));
    let exit = run::serve(
        &service,
        opener,
        instances,
        volumes,
        signal::boot_us,
        run::wall_us,
        std::thread::sleep,
    );
    std::process::exit(i32::from(exit.code()));
}

fn ran(scenario: &str) -> String {
    let scratch = Scratch::new(&format!("undecoded-{scenario}"));
    let config = configure(&scratch);
    let init = command("init", &config);
    assert_eq!(init.status.code(), Some(0), "{}", stderr(&init));
    let stdout = fs::File::create(scratch.path().join("stdout")).unwrap();
    let log = fs::File::create(scratch.path().join("stderr")).unwrap();
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "undecoded_lookups::child",
            "--exact",
            "--nocapture",
            "--test-threads",
            "1",
        ])
        .env(CHILD, scratch.path())
        .env(SCENARIO, scenario)
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(log));
    let mut child = ServiceChild(command.spawn().unwrap());
    await_line(&scratch, TICKS - 1, |_| true);
    child.signal(libc::SIGTERM);
    let code = exit_code(&mut child);
    let log = fs::read_to_string(scratch.path().join("stderr")).unwrap();
    assert_eq!(code, Some(0), "{scenario}: {log}");
    log
}

#[test]
fn a_looked_up_record_that_does_not_decode_is_named_once_with_its_key_and_the_decoder() {
    let line = format!(
        "kestrike-reconciler: tick 1: looked-up record volume#{ORPHAN} does not decode (Version); read it with \
         kestrike-record 'volume#{ORPHAN}'\n"
    );
    let logs = ["sound", "lost", "decodes"].map(ran);
    let counts = logs.each_ref().map(|log| {
        (
            log.matches(&line).count(),
            log.matches("does not decode").count(),
        )
    });
    assert_eq!(counts, [(1, 1), (1, 1), (0, 0)], "{logs:#?}");
}

#[test]
fn four_looked_up_records_are_named_three_on_the_first_tick_and_the_fourth_on_the_second() {
    let first = "kestrike-reconciler: tick 1: 4 looked-up records do not decode: volume#vol-7c (Version), \
                 volume#vol-7d (Version), volume#vol-7e (Version) and 1 more; read each with kestrike-record, the \
                 first as kestrike-record 'volume#vol-7c'\n";
    let second = format!(
        "kestrike-reconciler: tick 2: looked-up record volume#{ORPHAN} does not decode (Version); read it with \
         kestrike-record 'volume#{ORPHAN}'\n"
    );
    let log = ran("four");
    let counts = [first, second.as_str(), "not decode"].map(|line| log.matches(line).count());
    assert_eq!(counts, [1, 1, 2], "{log}");
}
