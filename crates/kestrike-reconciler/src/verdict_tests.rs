use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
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

use super::{Exit, OBSERVATION, observe, report};
use crate::cli::{self, Command};
use crate::config::{Service, load};
use crate::fixture::Scratch;

/// A volume source that gives one answer and records the zone of each call. One call stands for both describe
/// actions, as one call of the service's volume listing does.
struct FakeVolumes {
    answer: Result<Vec<ListedVolume>, Unlisted>,
    calls: Vec<Zone>,
    /// The sightings of the last call, until `sighted` takes them.
    sighted: Vec<(VolumeId, Vec<String>)>,
}

impl FakeVolumes {
    fn answering(answer: Result<Vec<ListedVolume>, Unlisted>) -> Self {
        Self {
            answer,
            calls: Vec::new(),
            sighted: Vec::new(),
        }
    }
}

impl VolumeSource for FakeVolumes {
    /// A failed listing leaves one sighting, as the service's listing leaves the sightings of the rows it read
    /// ahead of its refusal. A run prints no line of it.
    fn volumes(&mut self, zone: Zone) -> Result<Vec<ListedVolume>, Unlisted> {
        self.calls.push(zone);
        self.sighted = match self.answer {
            Ok(_) => Vec::new(),
            Err(Unlisted) => {
                let instance = "i-0000000000000000b".to_owned();
                vec![(VolumeId::new("vol-0a").unwrap(), vec![instance])]
            }
        };
        self.answer.clone()
    }

    /// Takes the sightings, as the service's listing does, so a second call returns none.
    fn sighted(&mut self) -> Vec<(VolumeId, Vec<String>)> {
        std::mem::take(&mut self.sighted)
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

/// A reading of the loop's clock, in microseconds, that differs from every other value of a run of these cases:
/// from each zone's number, each count of a first line and each exit code.
const NOW_US: u64 = 90_000_000;

/// One run over `answer` whose clock reads `now_us`: the text it wrote and its exit code. A run whose clock reads
/// calls the source once, for the zone the service's bounds hold, whatever the answer; the helper asserts that
/// call, and a case that pins the zone's number pins it on the bounds.
fn read(
    service: &Service,
    now_us: u64,
    answer: Result<Vec<ListedVolume>, Unlisted>,
) -> (String, u8) {
    let mut volumes = FakeVolumes::answering(answer);
    let mut out = Vec::new();
    let exit = report(&service.bounds, &mut volumes, || Ok(now_us), &mut out);
    assert_eq!(volumes.calls, [service.bounds.config().zone]);
    (String::from_utf8(out).unwrap(), exit.code())
}

/// The first line of a run over the fixture, zone 1 with the default `loss_ticks`: `volumes` in its place and,
/// for a complete read, the count of volume lines.
fn head(volumes: &str, listed: Option<usize>) -> String {
    let listed = listed.map_or_else(String::new, |listed| format!(" listed={listed}"));
    format!(
        "kestrike-reconciler: verdict zone=1 name=zz-fixture-1a volumes={volumes} observations=1 loss_run=2{listed}\n"
    )
}

/// The rows arrive out of ID order and one volume arrives twice in one form, its attachments in another order,
/// with a stated layout and a capacity the other volumes do not have. A further
/// volume states another layout. The read is complete, each volume prints once, in the
/// order of `VolumeId` (the shorter ID first, then IDs of one length by their bytes), and the one call names the
/// configured zone, zone 1.
#[test]
fn a_complete_read_prints_the_first_line_and_a_line_for_each_listed_volume_and_ends_0() {
    let scratch = Scratch::new("verdict-complete");
    let service = load(&scratch.config(|_| {})).unwrap();
    assert_eq!(service.bounds.config().zone, Zone(1));
    let layout = Layout {
        units: 64,
        slots: 3,
        slot_units: 3,
        entries: 64,
    };
    let attached = |order: [&str; 2]| ListedVolume {
        attachments: order.map(str::to_owned).to_vec(),
        units: 128,
        layout: Some(layout),
        ..volume("vol-0b", ListedVolumeState::InUse, VolumeStatus::Warning)
    };
    let other_layout = Layout {
        entries: layout.entries + 1,
        ..layout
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
    let (text, code) = read(&service, NOW_US, Ok(listing));
    let lines = [
        "volume=vol-f state=Available status=Ok verdict=Available\n",
        "volume=vol-0a state=InUse status=Ok verdict=Available\n",
        "volume=vol-0b state=InUse status=Warning verdict=Impaired\n",
        "volume=vol-0c state=Available status=Impaired verdict=Impaired\n",
        "volume=vol-0d state=InUse status=Ok verdict=Available\n",
    ];
    assert_eq!(text, head("complete", Some(5)) + &lines.concat());
    assert_eq!(code, 0);
}

/// A complete read that lists no volume ends 0 as well, and the first line carries the configured `loss_ticks`.
#[test]
fn a_complete_read_of_no_volume_ends_0_and_the_first_line_names_the_configured_loss_run() {
    let scratch = Scratch::new("verdict-empty");
    let service = load(&scratch.config(|config| config["loss_ticks"] = json!(3))).unwrap();
    let (text, code) = read(&service, NOW_US, Ok(Vec::new()));
    assert_eq!(
        text,
        "kestrike-reconciler: verdict zone=1 name=zz-fixture-1a volumes=complete observations=1 loss_run=3 listed=0\n"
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
    let service = load(&config).unwrap();
    assert_eq!(service.bounds.config().zone, Zone(7));
    let (text, code) = read(&service, NOW_US, Ok(Vec::new()));
    assert_eq!(
        text,
        "kestrike-reconciler: verdict zone=7 name=zz-fixture-1a volumes=complete observations=1 loss_run=2 listed=0\n"
    );
    assert_eq!(code, 0);
}

#[test]
fn a_failed_read_prints_incomplete_and_no_volume_line_and_ends_5() {
    let scratch = Scratch::new("verdict-failed");
    let service = load(&scratch.config(|_| {})).unwrap();
    let (text, code) = read(&service, NOW_US, Err(Unlisted));
    assert_eq!(text, head("incomplete", None));
    assert_eq!(code, 5);
}

/// The fake hands a failed listing's sighting out once, as the service's listing does
/// (`VolumeSource::sighted`): the first take behind a failed call returns the one sighting and a second take
/// returns none. A source that was not called holds none, and a whole answer leaves none.
#[test]
fn the_fake_volume_source_hands_a_failed_listing_s_sighting_out_once() {
    let mut failed = FakeVolumes::answering(Err(Unlisted));
    assert!(failed.sighted().is_empty());
    assert_eq!(failed.volumes(Zone(1)), Err(Unlisted));
    let instance = "i-0000000000000000b".to_owned();
    let sighting = (VolumeId::new("vol-0a").unwrap(), vec![instance]);
    assert_eq!(failed.sighted(), [sighting]);
    assert!(failed.sighted().is_empty());
    let mut whole = FakeVolumes::answering(Ok(Vec::new()));
    assert_eq!(whole.volumes(Zone(1)), Ok(Vec::new()));
    assert!(whole.sighted().is_empty());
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
    let (text, code) = read(&service, NOW_US, Ok(vec![unreported]));
    let line = "volume=vol-0a state=InUse status=InsufficientData verdict=none\n";
    assert_eq!(text, head("complete", Some(1)) + line);
    assert_eq!(code, 0);
}

/// The volume source gives a volume whose status is a word it does not know the status `UnknownWord`. Beside a
/// volume with no status row the read stays complete, neither volume has a verdict, and the two lines tell the two
/// apart.
#[test]
fn a_volume_under_an_unknown_status_word_prints_another_status_than_one_with_no_status_row() {
    let scratch = Scratch::new("verdict-unknown-word");
    let service = load(&scratch.config(|_| {})).unwrap();
    let listed = |id, status| volume(id, ListedVolumeState::InUse, status);
    let listing = vec![
        listed("vol-0a", VolumeStatus::InsufficientData),
        listed("vol-0b", VolumeStatus::UnknownWord),
    ];
    let (text, code) = read(&service, NOW_US, Ok(listing));
    let lines = [
        "volume=vol-0a state=InUse status=InsufficientData verdict=none\n",
        "volume=vol-0b state=InUse status=UnknownWord verdict=none\n",
    ];
    assert_eq!(text, head("complete", Some(2)) + &lines.concat());
    assert_eq!(code, 0);
}

/// One observation is below the loop's loss run, so a volume in state `error` never prints `Lost`.
/// The first read holds the four statuses that EC2 documents. The second holds the same four rows and a fifth whose
/// status is a word the listing does not know: the four lines read as in the first, and the fifth reads as they do.
#[test]
fn a_volume_in_state_error_prints_impaired_under_every_status() {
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
    let (text, code) = read(&service, NOW_US, Ok(listing));
    let lines = [
        "volume=vol-0a state=Error status=Ok verdict=Impaired\n",
        "volume=vol-0b state=Error status=Warning verdict=Impaired\n",
        "volume=vol-0c state=Error status=Impaired verdict=Impaired\n",
        "volume=vol-0d state=Error status=InsufficientData verdict=Impaired\n",
    ];
    assert_eq!(text, head("complete", Some(4)) + &lines.concat());
    assert_eq!(code, 0);
    let listing = vec![
        volume("vol-0a", ListedVolumeState::Error, VolumeStatus::Ok),
        volume("vol-0b", ListedVolumeState::Error, VolumeStatus::Warning),
        volume("vol-0c", ListedVolumeState::Error, VolumeStatus::Impaired),
        volume(
            "vol-0d",
            ListedVolumeState::Error,
            VolumeStatus::InsufficientData,
        ),
        volume(
            "vol-0e",
            ListedVolumeState::Error,
            VolumeStatus::UnknownWord,
        ),
    ];
    let (text, code) = read(&service, NOW_US, Ok(listing));
    let fifth = "volume=vol-0e state=Error status=UnknownWord verdict=Impaired\n";
    assert_eq!(text, head("complete", Some(5)) + &lines.concat() + fifth);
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
    let (text, code) = read(&service, NOW_US, Ok(listing.to_vec()));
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
/// name it in two forms, with a third volume's row between the pair. The loop's own volume read refuses the
/// listing the command takes, and the run reads that listing incomplete behind its one call and lists no second
/// time. The same listing with the second row in the first's form reads complete with its two volumes, so the
/// differing row alone ends the read. A refused read, of a listing in two forms or of a failed one, counts no
/// observation: a whole listing fed to the same memory under the same observation number behind it still counts
/// as that number's first, and starts an `error` run.
#[test]
fn a_volume_named_in_two_forms_reads_incomplete() {
    let scratch = Scratch::new("verdict-two-forms");
    let service = load(&scratch.config(|_| {})).unwrap();
    let first = || volume("vol-0a", ListedVolumeState::InUse, VolumeStatus::Ok);
    let other = || volume("vol-0b", ListedVolumeState::InUse, VolumeStatus::Ok);
    let errored = || volume("vol-0a", ListedVolumeState::Error, VolumeStatus::Ok);
    let unspent = |memory: &mut VolumeMemory, case: &str| {
        assert_eq!(
            volume_read(memory, Ok(vec![errored()]), 1, NOW_US),
            Ok(vec![errored()]),
            "{case}"
        );
        assert!(memory.erring(errored().volume, 1), "{case}");
    };
    let mut memory = VolumeMemory::new(&service.bounds);
    assert_eq!(
        volume_read(&mut memory, Err(Unlisted), 1, NOW_US),
        Err(Unlisted)
    );
    unspent(&mut memory, "a failed listing");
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
            layout: Some(Layout {
                units: 64,
                slots: 3,
                slot_units: 3,
                entries: 64,
            }),
            ..first()
        },
    ];
    let lines = [
        "volume=vol-0a state=InUse status=Ok verdict=Available\n",
        "volume=vol-0b state=InUse status=Ok verdict=Available\n",
    ];
    let (text, code) = read(&service, NOW_US, Ok(vec![first(), other(), first()]));
    assert_eq!(text, head("complete", Some(2)) + &lines.concat());
    assert_eq!(code, 0);
    for second in seconds {
        let listing = vec![first(), other(), second.clone()];
        let mut memory = VolumeMemory::new(&service.bounds);
        let taken = volume_read(&mut memory, Ok(listing.clone()), 1, NOW_US);
        assert_eq!(taken, Err(Unlisted), "{second:?}");
        unspent(&mut memory, &format!("{second:?}"));
        let (text, code) = read(&service, NOW_US, Ok(listing));
        assert_eq!(text, head("incomplete", None), "{second:?}");
        assert_eq!(code, 5, "{second:?}");
    }
}

/// A refused listing is fed as no listing to a memory that a whole listing fed one tick period earlier, as the
/// loop reads tick after tick on one memory. The earlier listing shows the volume in state `error` and starts
/// its run. A listing that names the volume in two forms, and a failed one, each leave the memory no row of the
/// volume and no health for the observation, and a whole listing behind either under the same observation number
/// starts the run anew, so the volume reads `Impaired` there and `Lost` behind one more whole listing a tick
/// period later, the run's second: a run that the refused listing left at none would read `Impaired` twice. The
/// two forms differ in the capacity, which the memory does not read, so a read that fed the rows and then
/// refused them would show the volume listed. The control feeds the same listing with the pair in one form: it
/// continues the run, and the volume reads `Lost` behind the same whole listing.
#[test]
fn a_refused_listing_behind_a_whole_one_feeds_the_memory_no_listing_and_ends_the_error_run() {
    let scratch = Scratch::new("verdict-refused-fed");
    let service = load(&scratch.config(|_| {})).unwrap();
    let bounds = &service.bounds;
    let tick_us = bounds.config().tick_us;
    let later_us = NOW_US + tick_us;
    let id = VolumeId::new("vol-0a").unwrap();
    let errored = || volume("vol-0a", ListedVolumeState::Error, VolumeStatus::Ok);
    let other = || volume("vol-0b", ListedVolumeState::InUse, VolumeStatus::Ok);
    // What a memory reads for the volume behind `middle`, fed as the second observation one tick period
    // behind a whole listing, then behind a whole listing under that same observation number, and then behind
    // one more whole listing a tick period later.
    let behind = |middle: Result<Vec<ListedVolume>, Unlisted>| {
        let mut memory = VolumeMemory::new(bounds);
        let whole = vec![errored(), other()];
        let first = volume_read(&mut memory, Ok(whole.clone()), 1, NOW_US);
        assert_eq!(first, Ok(whole));
        assert_eq!(memory.health(id, 1), Some(Health::Impaired));
        let taken = volume_read(&mut memory, middle, 2, later_us);
        let held = (memory.listed(id, 2), memory.health(id, 2));
        let again = volume_read(&mut memory, Ok(vec![errored()]), 2, later_us);
        assert_eq!(again, Ok(vec![errored()]));
        let at_second = memory.health(id, 2);
        let third = volume_read(&mut memory, Ok(vec![errored()]), 3, later_us + tick_us);
        assert_eq!(third, Ok(vec![errored()]));
        (taken, held, [at_second, memory.health(id, 3)])
    };
    let resized = ListedVolume {
        units: 65,
        ..errored()
    };
    let refused = [
        ("two forms", Ok(vec![errored(), other(), resized])),
        ("a failed listing", Err(Unlisted)),
    ];
    for (case, middle) in refused {
        let (taken, held, restarted) = behind(middle);
        assert_eq!(taken, Err(Unlisted), "{case}");
        assert_eq!(held, (false, None), "{case}");
        let anew = [Some(Health::Impaired), Some(Health::Lost)];
        assert_eq!(restarted, anew, "{case}");
    }
    let one_form = vec![errored(), other(), errored()];
    let (taken, held, continued) = behind(Ok(one_form.clone()));
    assert_eq!(taken, Ok(one_form));
    assert_eq!(held, (true, Some(Health::Lost)));
    assert_eq!(continued, [Some(Health::Lost), Some(Health::Lost)]);
}

/// The command's verdicts are the loop's. The loop's own volume read (`volume_read`, which feeds a listing to the
/// volume memory in `ZoneLoop::observe`) takes one listing at the loop's first tick, and the run over that
/// listing prints, for each volume the read returned, the health that memory holds for it: `Available`,
/// `Impaired`, or `none` where it holds no value. The healths are pinned on the memory and the lines are
/// written out, so the two do not agree on an empty memory.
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
    let lines = [
        "volume=vol-0a state=InUse status=Ok verdict=Available\n",
        "volume=vol-0b state=InUse status=Warning verdict=Impaired\n",
        "volume=vol-0c state=Error status=Ok verdict=Impaired\n",
        "volume=vol-0d state=Available status=InsufficientData verdict=none\n",
    ];
    let (text, code) = read(&service, NOW_US, Ok(listing));
    assert_eq!(text, head("complete", Some(4)) + &lines.concat());
    assert_eq!(code, 0);
}

/// The clock is read ahead of the source, so a clock that fails to read ends the run before any request, and the
/// run writes no line to its writer.
#[test]
fn a_boot_clock_that_fails_to_read_ends_1_with_no_line_on_its_writer_and_no_call() {
    let scratch = Scratch::new("verdict-clock");
    let service = load(&scratch.config(|_| {})).unwrap();
    let mut volumes = FakeVolumes::answering(Ok(Vec::new()));
    let mut out = Vec::new();
    let clock = || Err(io::Error::other("no clock"));
    let exit = report(&service.bounds, &mut volumes, clock, &mut out);
    assert!(matches!(exit, Exit::Clock(_)), "{exit:?}");
    assert_eq!(exit.code(), 1);
    assert_eq!(
        exit.diagnostic().as_deref(),
        Some("the boot clock: no clock")
    );
    assert!(out.is_empty());
    assert!(volumes.calls.is_empty());
    for made in [Exit::Complete, Exit::Incomplete] {
        assert_eq!(made.diagnostic(), None, "{made:?}");
    }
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
        let mut volumes = FakeVolumes::answering(answer);
        let exit = report(&service.bounds, &mut volumes, || Ok(NOW_US), &mut Refusing);
        assert_eq!(exit.code(), code);
        assert_eq!(volumes.calls, [Zone(1)]);
    }
}

/// ONE-OBSERVATION, at the memory: each run observes on a volume memory that no earlier run fed. A first run
/// lists a volume in use and a second, one tick period later, lists it in state `error` with a status value. The
/// second run's memory counts that listing as the volume's first `error` observation (`VolumeMemory::erring`). A
/// memory that the first run had fed would read the second listing, under the run's one observation number, as
/// a repeat of the first and carry the volume's run of zero, so it would show no `error` run. The control
/// carries one memory through two ticks one tick period apart, as the loop does, over the `error` row alone: it
/// reads the volume `Lost` at the second tick, so a count kept across the two listings shows at this spacing.
#[test]
fn each_run_observes_on_a_memory_no_earlier_run_fed() {
    let scratch = Scratch::new("verdict-fresh");
    let service = load(&scratch.config(|_| {})).unwrap();
    let bounds = &service.bounds;
    let tick_us = bounds.config().tick_us;
    let id = VolumeId::new("vol-0e").unwrap();
    let in_use = volume("vol-0e", ListedVolumeState::InUse, VolumeStatus::Ok);
    let errored = volume("vol-0e", ListedVolumeState::Error, VolumeStatus::Ok);
    let (first, _) = observe(bounds, Ok(vec![in_use]), NOW_US).unwrap();
    assert!(first.listed(id, OBSERVATION));
    assert!(!first.erring(id, OBSERVATION));
    let (second, rows) = observe(bounds, Ok(vec![errored.clone()]), NOW_US + tick_us).unwrap();
    assert_eq!(rows.len(), 1);
    assert!(second.erring(id, OBSERVATION));
    assert_eq!(second.health(id, OBSERVATION), Some(Health::Impaired));
    let mut carried = VolumeMemory::new(bounds);
    for (tick, now_us) in [(1, NOW_US), (2, NOW_US + tick_us)] {
        let taken = volume_read(&mut carried, Ok(vec![errored.clone()]), tick, now_us);
        assert_eq!(taken, Ok(vec![errored.clone()]));
    }
    assert_eq!(carried.health(id, 2), Some(Health::Lost));
}

/// No write: the fixture's `state` path names no entry before the runs, and the scratch directory holds the three
/// fixture files alone. The load, a complete run, an incomplete run, a run whose clock fails and two runs in a
/// row over one volume in state `error` each leave both so, and leave each fixture file the regular file it was,
/// with its mode, its modification time and its bytes. The case holds each fixture file open from before the
/// first snapshot to behind the last, so a file put in its place cannot take its inode number, and sets each
/// one's modification time to a fixed past value first, so a rewrite in place of the same bytes shows. The second
/// run over the `error` row prints `Impaired` as the first does: no count of the first reaches it. The two read
/// the clock one tick period apart, the first of them one tick period behind the runs before it: a spacing at
/// which a volume memory kept between runs and fed each listing under the next observation number would count
/// the second as the volume's second `error` observation and print `Lost`. A memory kept under the run's one
/// observation number prints `Impaired` here as a new one does;
/// `each_run_observes_on_a_memory_no_earlier_run_fed` holds the run's memory new. The case also sets the scratch
/// directory's own modification time to that past value ahead of the load and compares it behind the load and
/// behind each run, through one handle on the directory, opened as a directory and through no link. Making an
/// entry in a directory moves that time and removing one moves it again, so an entry that a run makes and
/// removes inside the run shows, though the entries that stand behind the run are the same; a run that set the
/// directory's time back itself would pass.
/// What the case holds is the scratch directory: its entries, its modification time, the three files and the
/// absent `state` path. A write a run makes outside that directory, or below an entry of it, is outside this
/// case.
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
    let directory = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(scratch.path())
        .unwrap();
    directory.set_modified(past).unwrap();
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
        let touched = directory.metadata().unwrap().modified().unwrap();
        assert_eq!(touched, past, "{run}: an entry was made or removed");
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
    let mut volumes = FakeVolumes::answering(Ok(Vec::new()));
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
        let (text, code) = read(&service, now_us, Ok(vec![errored.clone()]));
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

/// No write: the module reaches nothing beside what [`report`] is handed. Its `use` lines are these ten. In its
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
        "use kestrike::failover::attachments::Unlisted;",
        "use kestrike::failover::loss::Health;",
        "use kestrike::failover::records::VolumeId;",
        "use kestrike::failover::zone_loop::config::ZoneBounds;",
        "use kestrike::failover::zone_loop::evidence::{VolumeCondition, VolumeMemory, loss_run};",
        "use kestrike::failover::zone_loop::observe::volume_read;",
        "use kestrike::failover::zone_loop::sources::{ListedVolume, VolumeSource};",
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

/// The body of the function of `main.rs` that `opening` opens, to the line ahead of its closing brace.
fn body<'a>(main: &'a str, opening: &str) -> &'a str {
    let (_, rest) = main.split_once(opening).expect(opening);
    rest.split_once("\n}\n").expect(opening).0
}

const ENTRY: &str = "\nfn main() -> ExitCode {\n";
const COMMAND: &str = "\nfn verdict(service: &Service) -> u8 {\n";

/// No write, at the binary: the body of `fn verdict` in `main.rs` and the statements of `fn main` ahead of its
/// dispatch name nothing through which the binary opens the state directory or the store table. The names are
/// the ones `fn init` and `fn run` reach the two by: `State` and `.state(` in the first, `aws::table` and
/// `run::` in the second. The case finds each name in that function's body through the cut it bans the name
/// with, so a cut that took no text fails here. No case runs `fn verdict`, whose listing calls the provider, so
/// this one reads names, and `the_dispatch_hands_the_verdict_command_to_fn_verdict_alone` holds the arms of the
/// dispatch and the statements of `fn verdict`.
#[test]
fn the_binary_names_neither_the_state_directory_nor_the_table_in_or_ahead_of_its_verdict() {
    let main = include_str!("main.rs");
    let entry = body(main, ENTRY);
    let command = body(main, COMMAND);
    let init = body(main, "\nfn init(service: &Service) -> u8 {\n");
    let run = body(main, "\nfn run(service: &Service) -> u8 {\n");
    let opened = [
        ("State", init),
        (".state(", init),
        ("aws::table", run),
        ("run::", run),
    ];
    for (name, opener) in opened {
        assert!(opener.contains(name), "no opener names {name}");
        assert!(!entry.contains(name), "fn main: {name}");
        assert!(!command.contains(name), "fn verdict: {name}");
    }
}

/// The text of `fn main` from its dispatch to its end: the arms, the load of the configuration by the loader the
/// dispatch bound, and the one call of the function it bound.
const DISPATCH: &str = r#"    let (config, load, serve): (_, Load, fn(&Service) -> u8) = match command {
        Command::Check {
            config,
            candidate,
            words,
        } => return ExitCode::from(check(&config, &candidate, &words)),
        Command::Install {
            config,
            candidate,
            sha256,
            lock,
            directory,
            words,
        } => {
            let order = Order {
                config: &config,
                candidate: &candidate,
                sha256: &sha256,
                lock: &lock,
                directory: &directory,
                words: &words,
            };
            return ExitCode::from(install(&order));
        }
        Command::FormatSet => return ExitCode::from(print::word("kestrike-reconciler")),
        Command::Sealed { config, field } => {
            return ExitCode::from(viewers::sealed(&config, field.as_ref()));
        }
        Command::Report { config, file } => return ExitCode::from(viewers::report(&config, &file)),
        Command::RunningFile { kept } => {
            return ExitCode::from(running_file::word(&kept, running_file::manager));
        }
        Command::Init { config } => (config, config::load, init),
        Command::Run { config } => (config, config::load, run),
        Command::Verdict { config } => (config, config::load_unguarded, verdict),
        Command::Marks { file } => return ExitCode::from(marks(&file)),
        Command::Help => return ExitCode::from(help()),
    };
    let service = match load(&config) {
        Ok(service) => service,
        Err(error) => {
            cli::report(format_args!("{}: {error}", config.display()));
            return ExitCode::from(cli::EXIT_CONFIG);
        }
    };
    ExitCode::from(serve(&service))"#;

/// The dispatch, at the binary: `fn main` hands the `verdict` command to `fn verdict` and to no other function,
/// with the loader of a command that opens no state directory (`config::load_unguarded`), and hands `fn verdict`
/// no other command. The case holds the text of `fn main` from its dispatch to its end whole ([`DISPATCH`]), so
/// an arm of any shape, a second arm for the command, a name bound again behind the dispatch and a call of
/// another function ahead of the last statement each fail it, and nothing ahead of the dispatch names
/// `verdict`, so the name the arm hands on is the function's. The file names the command's variant in that one
/// arm alone, so no statement ahead of the dispatch takes the command by its variant and hands it elsewhere. The
/// body of `fn verdict` is its two statements and
/// no other: it builds the zone's listings and ends in the call of `process::verdict` over the zone's bounds and
/// the volume listing, so it hands the command on to no other function of the binary. No case runs
/// `fn verdict`, whose listing calls the provider, so this one reads the statements as text.
#[test]
fn the_dispatch_hands_the_verdict_command_to_fn_verdict_alone() {
    let main = include_str!("main.rs");
    let ahead = body(main, ENTRY).strip_suffix(DISPATCH);
    let ahead = ahead.expect("fn main ends in the dispatch, the load and the one call");
    assert!(!ahead.contains("verdict"), "ahead of the dispatch: {ahead}");
    assert_eq!(main.matches("Command::Verdict").count(), 1);
    let statements = [
        "    let (_, mut volumes) =",
        "        aws::listings(service).expect(\"config::load accepted the zone's listings\");",
        "    process::verdict(service.bounds(), &mut volumes)",
    ];
    assert_eq!(body(main, COMMAND), statements.join("\n"));
}
