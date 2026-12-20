use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use kestrike::failover::attachments::Unlisted;
use kestrike::failover::loss::Health;
use kestrike::failover::records::{Layout, VolumeId};
use kestrike::failover::standbys::Zone;
use kestrike::failover::zone_loop::evidence::{
    ListedVolumeState, VolumeCondition, VolumeMemory, VolumeStatus,
};
use kestrike::failover::zone_loop::observe::volume_read;
use kestrike::failover::zone_loop::sources::{ListedVolume, VolumeSource};
use serde_json::json;

use super::{Exit, report};
use crate::cli::{self, Command};
use crate::config::{Service, load};
use crate::fixture::Scratch;

/// A volume source that gives one answer and records the zone of each call. One call stands for both describe
/// actions, as one call of the service's volume listing does.
struct FakeVolumes {
    answer: Result<Vec<ListedVolume>, Unlisted>,
    calls: Vec<Zone>,
}

impl VolumeSource for FakeVolumes {
    fn volumes(&mut self, zone: Zone) -> Result<Vec<ListedVolume>, Unlisted> {
        self.calls.push(zone);
        self.answer.clone()
    }
}

fn volume(id: &str, state: ListedVolumeState, status: VolumeStatus) -> ListedVolume {
    ListedVolume {
        volume: VolumeId::new(id).unwrap(),
        condition: VolumeCondition { state, status },
        attachments: Vec::new(),
        units: 64,
        layout: None,
    }
}

/// A stated layout, the fixture's replacement layout.
fn layout() -> Layout {
    Layout {
        units: 64,
        slots: 3,
        slot_units: 3,
        entries: 64,
    }
}

/// A reading of the loop's clock, in microseconds, that differs from every other value of a run of these cases:
/// from each zone's number, each count of a first line and each exit code.
const NOW_US: u64 = 90_000_000;

/// One run over `answer` whose clock reads `now_us`: the text it wrote, its exit code and the zones its source was
/// called for. A run whose clock reads calls the source once, for the configured zone, whatever the answer.
fn read(
    service: &Service,
    now_us: u64,
    answer: Result<Vec<ListedVolume>, Unlisted>,
) -> (String, u8, Vec<Zone>) {
    let mut volumes = FakeVolumes {
        answer,
        calls: Vec::new(),
    };
    let mut out = Vec::new();
    let exit = report(&service.bounds, &mut volumes, || Ok(now_us), &mut out);
    assert_eq!(volumes.calls, [service.bounds.config().zone]);
    (String::from_utf8(out).unwrap(), exit.code(), volumes.calls)
}

/// The first line of a run over the fixture, zone 1 with the default `loss_ticks`: `volumes` in its place and,
/// for a complete read, the count of volume lines.
fn head(volumes: &str, listed: Option<usize>) -> String {
    let listed = listed.map_or_else(String::new, |listed| format!(" listed={listed}"));
    format!(
        "kestrike-reconciler: verdict zone=1 volumes={volumes} observations=1 loss_run=2{listed}\n"
    )
}

/// The rows arrive out of ID order and one volume arrives twice in one form, its attachments in another order,
/// with a stated layout, the configured replacement's, and a capacity the other volumes do not have. A further
/// volume states another layout than the configured one. The read is complete, each volume prints once, in the
/// order of `VolumeId` (the shorter ID first, then IDs of one length by their bytes), and the one call names the
/// configured zone.
#[test]
fn a_complete_read_prints_the_first_line_and_a_line_for_each_listed_volume_and_ends_0() {
    let scratch = Scratch::new("verdict-complete");
    let service = load(&scratch.config(|_| {})).unwrap();
    assert_eq!(service.bounds.config().replacement, layout());
    let attached = |order: [&str; 2]| ListedVolume {
        attachments: order.map(str::to_owned).to_vec(),
        units: 128,
        layout: Some(layout()),
        ..volume("vol-0b", ListedVolumeState::InUse, VolumeStatus::Warning)
    };
    let other_layout = Layout {
        entries: 65,
        ..layout()
    };
    let listing = vec![
        volume(
            "vol-0c",
            ListedVolumeState::Available,
            VolumeStatus::Impaired,
        ),
        attached(["i-0000000000000000b", "i-0000000000000000c"]),
        ListedVolume {
            layout: Some(other_layout),
            ..volume("vol-0d", ListedVolumeState::InUse, VolumeStatus::Ok)
        },
        volume("vol-0a", ListedVolumeState::InUse, VolumeStatus::Ok),
        volume("vol-f", ListedVolumeState::Available, VolumeStatus::Ok),
        attached(["i-0000000000000000c", "i-0000000000000000b"]),
    ];
    let (text, code, calls) = read(&service, NOW_US, Ok(listing));
    let lines = [
        "volume=vol-f state=Available status=Ok verdict=Available\n",
        "volume=vol-0a state=InUse status=Ok verdict=Available\n",
        "volume=vol-0b state=InUse status=Warning verdict=Impaired\n",
        "volume=vol-0c state=Available status=Impaired verdict=Impaired\n",
        "volume=vol-0d state=InUse status=Ok verdict=Available\n",
    ];
    assert_eq!(text, head("complete", Some(5)) + &lines.concat());
    assert_eq!(code, 0);
    assert_eq!(calls, [Zone(1)]);
}

/// A complete read that lists no volume ends 0 as well, and the first line carries the configured `loss_ticks`.
#[test]
fn a_complete_read_of_no_volume_ends_0_and_the_first_line_names_the_configured_loss_run() {
    let scratch = Scratch::new("verdict-empty");
    let service = load(&scratch.config(|config| config["loss_ticks"] = json!(3))).unwrap();
    let (text, code, _) = read(&service, NOW_US, Ok(Vec::new()));
    assert_eq!(
        text,
        "kestrike-reconciler: verdict zone=1 volumes=complete observations=1 loss_run=3 listed=0\n"
    );
    assert_eq!(code, 0);
}

/// The source's call and the first line carry the configured zone: a fixture in zone 7, a number no other value
/// of a run holds, its clock reading included, is called for zone 7 and prints `zone=7`.
#[test]
fn the_source_call_and_the_first_line_carry_the_configured_zone() {
    let scratch = Scratch::new("verdict-zone");
    let config = scratch.config(|config| config["zone"] = json!(7));
    scratch.directory(|directory| {
        directory["zone"] = json!(7);
        for host in directory["hosts"].as_array_mut().unwrap() {
            host["zone"] = json!(7);
        }
    });
    let (text, code, calls) = read(&load(&config).unwrap(), NOW_US, Ok(Vec::new()));
    assert_eq!(
        text,
        "kestrike-reconciler: verdict zone=7 volumes=complete observations=1 loss_run=2 listed=0\n"
    );
    assert_eq!(code, 0);
    assert_eq!(calls, [Zone(7)]);
}

#[test]
fn a_failed_read_prints_incomplete_and_no_volume_line_and_ends_5() {
    let scratch = Scratch::new("verdict-failed");
    let service = load(&scratch.config(|_| {})).unwrap();
    let (text, code, calls) = read(&service, NOW_US, Err(Unlisted));
    assert_eq!(text, head("incomplete", None));
    assert_eq!(code, 5);
    assert_eq!(calls, [Zone(1)]);
}

/// The volume source gives a volume its status listing left out the status `InsufficientData`, the row this case
/// feeds: the read stays complete and the volume has no verdict.
#[test]
fn a_listed_volume_with_no_status_row_prints_insufficient_data_and_no_verdict_in_a_complete_read() {
    let scratch = Scratch::new("verdict-no-status");
    let service = load(&scratch.config(|_| {})).unwrap();
    let unreported = volume(
        "vol-0a",
        ListedVolumeState::InUse,
        VolumeStatus::InsufficientData,
    );
    let (text, code, _) = read(&service, NOW_US, Ok(vec![unreported]));
    let line = "volume=vol-0a state=InUse status=InsufficientData verdict=none\n";
    assert_eq!(text, head("complete", Some(1)) + line);
    assert_eq!(code, 0);
}

/// One observation is below the loop's loss run, so a volume in state `error` never prints `Lost`.
#[test]
fn a_volume_in_state_error_prints_impaired_or_none_under_insufficient_data() {
    let scratch = Scratch::new("verdict-error");
    let service = load(&scratch.config(|_| {})).unwrap();
    let listing = vec![
        volume("vol-0a", ListedVolumeState::Error, VolumeStatus::Ok),
        volume("vol-0b", ListedVolumeState::Error, VolumeStatus::Warning),
        volume("vol-0c", ListedVolumeState::Error, VolumeStatus::Impaired),
        volume(
            "vol-0d",
            ListedVolumeState::Error,
            VolumeStatus::InsufficientData,
        ),
    ];
    let (text, code, _) = read(&service, NOW_US, Ok(listing));
    let lines = [
        "volume=vol-0a state=Error status=Ok verdict=Impaired\n",
        "volume=vol-0b state=Error status=Warning verdict=Impaired\n",
        "volume=vol-0c state=Error status=Impaired verdict=Impaired\n",
        "volume=vol-0d state=Error status=InsufficientData verdict=none\n",
    ];
    assert_eq!(text, head("complete", Some(4)) + &lines.concat());
    assert_eq!(code, 0);
}

/// A state other than in use or available reads impaired under status `Ok` as under any other status value, and
/// each state prints under its variant name.
#[test]
fn a_volume_in_a_state_other_than_in_use_or_available_prints_impaired_under_ok() {
    let scratch = Scratch::new("verdict-states");
    let service = load(&scratch.config(|_| {})).unwrap();
    let states = [
        ("vol-0a", ListedVolumeState::Creating, "Creating"),
        ("vol-0b", ListedVolumeState::Deleting, "Deleting"),
        ("vol-0c", ListedVolumeState::Deleted, "Deleted"),
        ("vol-0d", ListedVolumeState::Available, "Available"),
    ];
    let listing = states.map(|(id, state, _)| volume(id, state, VolumeStatus::Ok));
    let (text, code, _) = read(&service, NOW_US, Ok(listing.to_vec()));
    let lines = states.map(|(id, _, name)| {
        let verdict = if name == "Available" {
            "Available"
        } else {
            "Impaired"
        };
        format!("volume={id} state={name} status=Ok verdict={verdict}\n")
    });
    assert_eq!(text, head("complete", Some(4)) + &lines.concat());
    assert_eq!(code, 0);
}

/// Two rows of one volume that differ in the condition, the attachment entries, the capacity or the stated layout
/// name it in two forms, by the loop's own volume read, which refuses the pair. The run reads such a listing
/// incomplete behind its one call and lists no second time.
#[test]
fn a_volume_named_in_two_forms_reads_incomplete() {
    let scratch = Scratch::new("verdict-two-forms");
    let service = load(&scratch.config(|_| {})).unwrap();
    let first = || volume("vol-0a", ListedVolumeState::InUse, VolumeStatus::Ok);
    let seconds = [
        volume("vol-0a", ListedVolumeState::InUse, VolumeStatus::Warning),
        ListedVolume {
            attachments: vec!["i-0000000000000000b".to_owned()],
            ..first()
        },
        ListedVolume {
            units: 65,
            ..first()
        },
        ListedVolume {
            layout: Some(layout()),
            ..first()
        },
    ];
    for second in seconds {
        let mut memory = VolumeMemory::new(&service.bounds);
        let pair = vec![first(), second.clone()];
        let taken = volume_read(&mut memory, Ok(pair), 1, NOW_US);
        assert_eq!(taken, Err(Unlisted), "{second:?}");
        let other = volume("vol-0b", ListedVolumeState::InUse, VolumeStatus::Ok);
        let (text, code, calls) = read(&service, NOW_US, Ok(vec![first(), other, second.clone()]));
        assert_eq!(text, head("incomplete", None), "{second:?}");
        assert_eq!(code, 5, "{second:?}");
        assert_eq!(calls, [Zone(1)], "{second:?}");
    }
}

/// The command's verdicts are the loop's. The loop's own volume read (`volume_read`, the one feed of the volume
/// memory in `ZoneLoop::observe`) takes one listing at the loop's first tick, and the run over that listing
/// prints, for each row the read returned, the health that memory holds for the volume: `Available`, `Impaired`,
/// or `none` where it holds no value. The three healths are pinned, so the two do not agree on an empty memory.
#[test]
fn each_volume_line_carries_the_health_the_loops_volume_read_holds_for_the_volume() {
    let scratch = Scratch::new("verdict-health");
    let service = load(&scratch.config(|_| {})).unwrap();
    let listing = vec![
        volume("vol-0c", ListedVolumeState::Error, VolumeStatus::Ok),
        volume("vol-0a", ListedVolumeState::InUse, VolumeStatus::Ok),
        volume(
            "vol-0d",
            ListedVolumeState::Available,
            VolumeStatus::InsufficientData,
        ),
        volume("vol-0b", ListedVolumeState::InUse, VolumeStatus::Warning),
        volume("vol-0a", ListedVolumeState::InUse, VolumeStatus::Ok),
    ];
    let mut memory = VolumeMemory::new(&service.bounds);
    let rows = volume_read(&mut memory, Ok(listing.clone()), 1, NOW_US).unwrap();
    assert_eq!(rows, listing);
    let held: Vec<Option<Health>> = ["vol-0a", "vol-0b", "vol-0c", "vol-0d"]
        .map(|id| memory.health(VolumeId::new(id).unwrap(), 1))
        .to_vec();
    let pinned = [
        Some(Health::Available),
        Some(Health::Impaired),
        Some(Health::Impaired),
        None,
    ];
    assert_eq!(held, pinned);
    let mut listed: Vec<&ListedVolume> = rows.iter().collect();
    listed.sort_by_key(|row| row.volume);
    listed.dedup_by_key(|row| row.volume);
    let lines: String = (listed.iter())
        .map(|row| {
            let VolumeCondition { state, status } = row.condition;
            let verdict = (memory.health(row.volume, 1))
                .map_or_else(|| "none".to_owned(), |health| format!("{health:?}"));
            let id = row.volume.as_str();
            format!("volume={id} state={state:?} status={status:?} verdict={verdict}\n")
        })
        .collect();
    let (text, code, _) = read(&service, NOW_US, Ok(listing));
    assert_eq!(text, head("complete", Some(4)) + &lines);
    assert_eq!(code, 0);
}

/// The clock is read ahead of the source, so a clock that fails to read ends the run before any request, and the
/// run writes no line to its writer.
#[test]
fn a_boot_clock_that_fails_to_read_ends_1_with_no_line_on_its_writer_and_no_call() {
    let scratch = Scratch::new("verdict-clock");
    let service = load(&scratch.config(|_| {})).unwrap();
    let mut volumes = FakeVolumes {
        answer: Ok(Vec::new()),
        calls: Vec::new(),
    };
    let mut out = Vec::new();
    let clock = || Err(io::Error::other("no clock"));
    let exit = report(&service.bounds, &mut volumes, clock, &mut out);
    assert!(matches!(exit, Exit::Clock(_)), "{exit:?}");
    assert_eq!(exit.code(), 1);
    assert!(out.is_empty());
    assert!(volumes.calls.is_empty());
}

/// A writer that refuses every write, as a standard output whose reader closed does.
struct Refusing;

impl Write for Refusing {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::ErrorKind::BrokenPipe.into())
    }

    fn flush(&mut self) -> io::Result<()> {
        Err(io::ErrorKind::BrokenPipe.into())
    }
}

#[test]
fn the_exit_status_stands_when_the_writer_refuses_the_lines() {
    let scratch = Scratch::new("verdict-refusing");
    let service = load(&scratch.config(|_| {})).unwrap();
    for (answer, code) in [(Ok(Vec::new()), 0), (Err(Unlisted), 5)] {
        let mut volumes = FakeVolumes {
            answer,
            calls: Vec::new(),
        };
        let exit = report(&service.bounds, &mut volumes, || Ok(NOW_US), &mut Refusing);
        assert_eq!(exit.code(), code);
        assert_eq!(volumes.calls, [Zone(1)]);
    }
}

/// No write: the fixture's `state` path names no entry before the runs, and the scratch directory holds the three
/// fixture files alone. The load, a complete run, an incomplete run, a run whose clock fails and two runs in a
/// row over one volume in state `error` each leave both so, and leave each fixture file the regular file it was,
/// with its mode, its modification time and its bytes. The case holds each fixture file open from before the
/// first snapshot to behind the last, so a file put in its place cannot take its inode number, and sets each
/// one's modification time to a fixed past value first, so a rewrite in place of the same bytes shows. The second
/// run over the `error` row prints `Impaired` as the first does: no count of the first reaches it. The two read
/// the clock one tick period apart, the first of them one tick period behind the runs before it: a spacing at
/// which a volume memory kept between runs would count each listing as the next observation of the volume's
/// `error` run. What the case holds is the scratch directory: its entries, the three files and the absent `state`
/// path. A write a run makes outside that directory is outside this case.
#[test]
fn a_run_creates_no_entry_at_the_configured_state_path() {
    let scratch = Scratch::new("verdict-no-write");
    let config = scratch.config(|_| {});
    let files = ["config.json", "directory.json", "status.key"];
    let past = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    let held = files.map(|name| {
        let file = fs::File::open(scratch.path().join(name)).unwrap();
        file.set_modified(past).unwrap();
        file
    });
    let inputs = || {
        files.map(|name| {
            let path = scratch.path().join(name);
            let entry = fs::symlink_metadata(&path).unwrap();
            assert!(entry.is_file(), "{name} is no regular file");
            let modified = entry.modified().unwrap();
            let bytes = fs::read(&path).unwrap();
            (entry.dev(), entry.ino(), entry.mode(), modified, bytes)
        })
    };
    let original = inputs();
    assert!(original.iter().all(|file| file.3 == past));
    let service = load(&config).unwrap();
    let state = scratch.path().join("state");
    assert_eq!(service.state(), state);
    let entries = || {
        let mut names: Vec<String> = fs::read_dir(scratch.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    };
    let unchanged = |run: &str| {
        assert_eq!(entries(), files, "{run}");
        assert!(inputs() == original, "{run}: a fixture file changed");
        let absent = fs::symlink_metadata(&state).unwrap_err();
        assert_eq!(absent.kind(), io::ErrorKind::NotFound, "{run}");
    };
    unchanged("the load");
    let listing = vec![volume("vol-0a", ListedVolumeState::InUse, VolumeStatus::Ok)];
    assert_eq!(read(&service, NOW_US, Ok(listing)).1, 0);
    unchanged("a complete run");
    assert_eq!(read(&service, NOW_US, Err(Unlisted)).1, 5);
    unchanged("an incomplete run");
    let mut volumes = FakeVolumes {
        answer: Ok(Vec::new()),
        calls: Vec::new(),
    };
    let clock = || Err(io::Error::other("no clock"));
    let exit = report(&service.bounds, &mut volumes, clock, &mut Vec::new());
    assert!(matches!(exit, Exit::Clock(_)), "{exit:?}");
    assert!(volumes.calls.is_empty());
    unchanged("a run whose clock fails");
    let errored = volume("vol-0a", ListedVolumeState::Error, VolumeStatus::Ok);
    let line = "volume=vol-0a state=Error status=Ok verdict=Impaired\n";
    let tick_us = service.bounds.config().tick_us;
    let runs = [
        ("a first run over state error", NOW_US + tick_us),
        ("a second one", NOW_US + 2 * tick_us),
    ];
    for (run, now_us) in runs {
        let service = load(&config).unwrap();
        let (text, code, _) = read(&service, now_us, Ok(vec![errored.clone()]));
        assert_eq!(text, head("complete", Some(1)) + line, "{run}");
        assert_eq!(code, 0, "{run}");
        unchanged(run);
    }
    drop(held);
}

/// No write: the command's module names neither the state directory, the store client nor the table, by the
/// names through which this crate reaches each.
#[test]
fn the_module_names_neither_the_state_directory_the_store_client_nor_the_table() {
    let source = include_str!("verdict.rs");
    let names = [
        ("the state directory", "state::"),
        ("the state directory", "State"),
        ("the state directory", ".state"),
        ("the store client", "storage::"),
        ("the store client", "Client"),
        ("the store client", "Reconciler"),
        ("the store client", "Watermark"),
        ("the table", "aws::"),
        ("the table", ".table"),
        ("the table", "Table"),
        ("the table", "dynamodb"),
        ("the table", "Dynamo"),
    ];
    for (what, name) in names {
        assert!(!source.contains(name), "{what}: {name}");
    }
}

/// No write: the module reaches nothing beside what [`report`] is handed. Its `use` lines are these nine. In its
/// code, the lines outside them and outside its comments, the lower-case names that stand ahead of `::` are `cli`
/// and `io` alone, `cli` names an exit code each time, and no line names a standard stream, a print macro or the
/// one path the zone's bounds hold, the directory file's. A file, a lock, a process or a second sink therefore
/// needs another import or another path, and either changes this case.
#[test]
fn the_module_reaches_nothing_beside_what_its_run_is_handed() {
    let source = include_str!("verdict.rs");
    let (imports, code): (Vec<&str>, Vec<&str>) = (source.lines())
        .filter(|line| !line.trim_start().starts_with("//"))
        .partition(|line| line.starts_with("use "));
    let handed = [
        "use std::collections::BTreeMap;",
        "use std::io::{self, Write};",
        "use kestrike::failover::loss::Health;",
        "use kestrike::failover::records::VolumeId;",
        "use kestrike::failover::zone_loop::config::ZoneBounds;",
        "use kestrike::failover::zone_loop::evidence::{VolumeCondition, VolumeMemory, loss_run};",
        "use kestrike::failover::zone_loop::observe::volume_read;",
        "use kestrike::failover::zone_loop::sources::VolumeSource;",
        "use crate::cli;",
    ];
    assert_eq!(imports, handed);
    let mut opened = BTreeSet::new();
    for line in &code {
        for (at, _) in line.match_indices("::") {
            let name = line[..at]
                .rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .next()
                .unwrap();
            if name.starts_with(|c: char| c.is_ascii_lowercase()) {
                opened.insert(name);
            }
        }
    }
    assert_eq!(opened, BTreeSet::from(["cli", "io"]));
    let code = code.join("\n");
    let codes = code.matches("cli::EXIT_").count();
    assert_eq!(code.matches("cli::").count(), codes);
    for name in ["stdout", "stderr", "print", "directory"] {
        assert!(!code.contains(name), "{name}");
    }
}

#[test]
fn the_command_line_takes_the_word_with_its_configuration() {
    let words = [
        "verdict",
        "--config",
        "/etc/kestrike-reconciler/config.json",
    ];
    let config = PathBuf::from(words[2]);
    assert_eq!(
        cli::parse(&words.map(str::to_owned)),
        Ok(Command::Verdict { config })
    );
}

/// No write: no case may run the binary's `verdict` over a configuration that loads, since it would call the
/// provider, so this case reads the binary's text. `fn main` ends in the dispatch that hands the word to
/// `fn verdict`, calls each command's function there alone, and names neither the state directory, the table nor
/// the service's run. Ahead of the dispatch `fn main` is held whole: it parses the command line and loads the
/// configuration, and it returns early for a refused one alone, so no statement there ends the word's run or
/// writes ahead of it. `fn verdict` is held whole: it hands `verdict::report` the zone's bounds, the volume
/// listing, the boot clock and standard output, names a failed clock on standard error and returns the run's own
/// exit code. An edit of `fn main` or of `fn verdict` therefore changes this case with it.
#[test]
fn the_binary_hands_the_command_its_bounds_listing_clock_and_standard_output_and_returns_its_code()
{
    let main = include_str!("main.rs");
    let body = |opening: &str| {
        let (_, rest) = main.split_once(opening).unwrap();
        rest.split_once("\n}\n").unwrap().0
    };
    let entry = body("\nfn main() -> ExitCode {\n");
    let dispatch = [
        "    ExitCode::from(match command {",
        "        Command::Init { .. } => init(&service),",
        "        Command::Run { .. } => run(&service),",
        "        Command::Verdict { .. } => verdict(&service),",
        "    })",
    ];
    assert!(entry.ends_with(&dispatch.join("\n")));
    assert_eq!(entry.matches("(&service)").count(), 3);
    for name in ["State", ".state", "aws::", "run::"] {
        assert!(!entry.contains(name), "fn main: {name}");
    }
    let ahead = [
        "    let args: Result<Vec<String>, _> = std::env::args_os()",
        "        .skip(1)",
        "        .map(std::ffi::OsString::into_string)",
        "        .collect();",
        "    let parsed = args",
        "        .map_err(|arg| format!(\"argument {arg:?} is not valid UTF-8\"))",
        "        .and_then(|args| cli::parse(&args));",
        "    let command = match parsed {",
        "        Ok(command) => command,",
        "        Err(error) => {",
        "            cli::report(format_args!(\"{error}\\n{}\", cli::USAGE.trim_end()));",
        "            return ExitCode::from(cli::EXIT_CONFIG);",
        "        }",
        "    };",
        "    let (Command::Init { config } | Command::Run { config } | Command::Verdict { config }) =",
        "        &command;",
        "    let service = match config::load(config) {",
        "        Ok(service) => service,",
        "        Err(error) => {",
        "            cli::report(format_args!(\"{}: {error}\", config.display()));",
        "            return ExitCode::from(cli::EXIT_CONFIG);",
        "        }",
        "    };",
        "",
    ];
    assert_eq!(
        entry.strip_suffix(&dispatch.join("\n")),
        Some(ahead.join("\n").as_str())
    );
    let command = [
        "    let (_, mut volumes) =",
        "        aws::listings(service).expect(\"config::load accepted the zone's listings\");",
        "    let exit = verdict::report(",
        "        service.bounds(),",
        "        &mut volumes,",
        "        signal::boot_us,",
        "        &mut std::io::stdout(),",
        "    );",
        "    if let verdict::Exit::Clock(error) = &exit {",
        "        cli::report(format_args!(\"the boot clock: {error}\"));",
        "    }",
        "    exit.code()",
    ];
    assert_eq!(
        body("\nfn verdict(service: &Service) -> u8 {\n"),
        command.join("\n")
    );
}
