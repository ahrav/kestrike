use super::second::{PAGE_OF_THE_BIND, between, later, page_of, placed, records, unit_state};
use super::*;

const PAIR: [Holds; 2] = [EBS, EBS];
const WITH_ENIS: [Holds; 2] = [EBS_ENI, EBS_ENI];
const RETIREMENT: &str = "../../docs/runbooks/failover/RB-retirement.md";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    ReleasedAheadOfTheDetach,
    ReleasedBehindIt,
    RecordStands,
    RecordStandsAtTheNextBoot,
    ClearedAtTheNextBoot,
    ClearedBehindTheFirst,
}

const ENDS: [End; 6] = [
    End::ReleasedAheadOfTheDetach,
    End::ReleasedBehindIt,
    End::RecordStands,
    End::RecordStandsAtTheNextBoot,
    End::ClearedAtTheNextBoot,
    End::ClearedBehindTheFirst,
];

impl End {
    fn next_boot(self) -> bool {
        !matches!(
            self,
            Self::ReleasedAheadOfTheDetach | Self::ReleasedBehindIt | Self::RecordStands
        )
    }
}

fn detached(host: &Host, b: bool) -> (String, u8, Vec<(String, String)>) {
    let binder = host.world.tool(owner(b));
    let others: Vec<PathBuf> = (host.names[usize::from(b)])
        .then(|| host.world.dir(owner(!b)))
        .into_iter()
        .collect();
    let ended = binder.release_expecting(&others, volume(b), true).0;
    let writes = binder.kernel.writes.take();
    match ended {
        Ok(Released::Cleared { .. }) => ("cleared".to_owned(), 0, writes),
        Ok(released) => (format!("{released:?}"), 0, writes),
        Err(error) => (format!("{error}"), 1, writes),
    }
}

fn both_bound(sets: [Holds; 2]) -> Host {
    let host = Host::new(sets, &placed(sets, Some(X), Some(Y)), BOOT, false);
    for b in [false, true] {
        let (line, status, _) = host.act(Act::Bind(b));
        assert_eq!(status, 0, "premise: {line}");
    }
    host
}

fn left(sets: [Holds; 2], end: End) -> Host {
    if !end.next_boot() {
        let mut host = both_bound(sets);
        if end == End::ReleasedAheadOfTheDetach {
            assert_eq!(host.act(Act::Release(true)).1, 0, "premise");
        }
        host.world.leave(Y);
        if end == End::ReleasedBehindIt {
            let (line, status, _) = detached(&host, true);
            assert_eq!(status, 0, "premise: {line}");
            assert!(line.starts_with("Skipped"), "premise: {line}");
        }
        return host;
    }
    let host = later(sets, Some(X), None);
    if end == End::ClearedBehindTheFirst {
        assert_eq!(host.act(Act::Unit(false)).1, 0, "premise");
    }
    if end != End::RecordStandsAtTheNextBoot {
        let (line, status, writes) = detached(&host, true);
        assert_eq!((line.as_str(), status), ("cleared", 0), "premise");
        assert!(writes.is_empty(), "premise: {writes:?}");
    }
    host
}

fn state(host: &Host, b: bool) -> &'static str {
    match host.key()[usize::from(b)] {
        0 => "no record",
        1 => "earlier record",
        2 => "bound",
        _ => "record of this boot, not bound",
    }
}

fn rebooted(host: &Host, sets: [Holds; 2], boot: &'static str) -> Host {
    let mut next = Walk {
        sets,
        records: records(host),
        layout: placed(sets, Some(X), None),
        replaced: false,
        boot,
    }
    .host();
    next.names = host.names;
    next
}

const FIRST: [&str; 4] = ["unit", "bind", "release", "release --detached"];

fn typed_by(host: &Host, b: bool, what: &str) -> (String, u8, Vec<(String, String)>) {
    match what {
        "unit" => host.act(Act::Unit(b)),
        "bind" => host.act(Act::Bind(b)),
        "release" => host.act(Act::Release(b)),
        _ => detached(host, b),
    }
}

#[test]
fn leaves_each_act_of_the_first_behind_each_end_of_the_second() {
    for sets in [PAIR, WITH_ENIS] {
        for end in ENDS {
            for stands in [true, false] {
                for named in [true, false] {
                    for what in FIRST {
                        let mut host = left(sets, end);
                        if !stands {
                            fs::remove_dir_all(host.world.dir(Owner::B)).unwrap();
                        }
                        host.names = [named, true];
                        let before = state(&host, false);
                        let stood = host.world.driver(F);
                        let (line, status, writes) = typed_by(&host, false, what);
                        let foreign = (writes.iter())
                            .filter(|(path, value)| {
                                [Y, F].iter().any(|bdf| path.contains(bdf) || value == bdf)
                            })
                            .count();
                        assert_eq!(foreign, 0, "{sets:?} {end:?} {what}: {writes:?}");
                        assert_eq!(host.world.driver(F), stood, "{sets:?} {end:?} {what}");
                        println!(
                            "LEAVES | {sets:?} | {end:?} | directory {} | {} | {before} | {what} | {line} {status} | {}",
                            if stands { "stands" } else { "gone" },
                            if named { "named" } else { "not named" },
                            state(&host, false),
                        );
                    }
                }
            }
        }
    }
}

fn step_7_names_the_unit() -> bool {
    let retirement = page_of(RETIREMENT);
    let step = between(
        &retirement,
        "### Step 7: Detach a stray attachment that no entry binds",
        "## A fence stopped with no flip committed",
    );
    ["kestrike-bind.service", "/etc/kestrike/bind.env"]
        .iter()
        .any(|name| step.contains(name))
}

#[test]
fn the_unit_reads_active_at_the_boot_behind_the_leaving_of_the_owner_whom_it_served() {
    let page = page_of(PAGE_OF_THE_BIND);
    let listed = between(
        &page,
        "Each unit of `{namespace_units}`, ",
        " none of them takes a start ahead of a run that exited 0",
    );
    for words in [
        "a hosted client, whatever its state directory",
        "names this unit in `Requisite=` and in `After=`",
    ] {
        assert!(listed.contains(words), "premise: {words}");
    }
    let mut ends = Vec::new();
    for end in [
        End::ReleasedAheadOfTheDetach,
        End::ReleasedBehindIt,
        End::RecordStands,
    ] {
        let next = || rebooted(&left(PAIR, end), PAIR, LATER_BOOT);
        let passed = next();
        let (line, status, _) = passed.act(Act::Unit(false));
        assert_eq!(
            unit_state(status),
            "active",
            "control: the file names the first owner's bind, {end:?}: {line}"
        );
        let host = next();
        let (line, status, _) = host.act(Act::Unit(!step_7_names_the_unit()));
        println!("UNIT | {end:?} | {line} {status} | {}", unit_state(status));
        if unit_state(status) != "active" {
            ends.push(format!("{end:?}: {line} {status}"));
        }
    }
    assert!(
        ends.is_empty(),
        "the unit serves the owner who left, and each client of the host names it in Requisite=: {}",
        ends.join("; ")
    );
}

#[test]
fn a_release_typed_as_in_the_bind_restores_behind_the_other_owner_s_leaving() {
    let page = page_of(PAGE_OF_THE_BIND);
    let rollback = between(
        &page,
        "- **Rollback or roll-forward:** `kestrike-bind --release --state-dir {bind_state_dir}`,",
        " returns the controller to `nvme`",
    );
    let as_in_the_bind = rollback.contains("for each other owner as in the bind");
    let gone = || {
        let host = left(PAIR, End::ReleasedBehindIt);
        fs::remove_dir_all(host.world.dir(Owner::B)).unwrap();
        host
    };
    let mut present = gone();
    present.names = [false, false];
    let (line, status, _) = present.act(Act::Release(false));
    assert_eq!(status, 0, "control: the directories that stand: {line}");
    let mut host = gone();
    host.names = [as_in_the_bind, false];
    let (line, status, writes) = host.act(Act::Release(false));
    assert!(writes.is_empty() || status == 0, "{writes:?}");
    assert_eq!(
        status,
        0,
        "the command of the page names the directory that was taken away: {line}; the first owner is {}",
        state(&host, false)
    );
}

#[test]
fn leaves_with_his_interface_as_well() {
    let away = |boot, records| {
        let mut layout = placed(WITH_ENIS, Some(X), None);
        layout.retain(|(device, _)| *device != Device::EniOf(true));
        Walk {
            sets: WITH_ENIS,
            records,
            layout,
            replaced: false,
            boot,
        }
        .host()
    };
    let kept = first_boot(WITH_ENIS);
    for what in FIRST {
        let host = away(LATER_BOOT, kept.clone());
        let (line, status, _) = typed_by(&host, true, what);
        println!(
            "INTERFACE | second {what} | {line} {status} | {}",
            state(&host, true)
        );
        assert_ne!(status, 0, "{what}: {line}");
        assert_eq!(
            records(&host)[1],
            kept[1],
            "{what} keeps the record as it was"
        );
        let host = away(LATER_BOOT, kept.clone());
        let (line, status, _) = typed_by(&host, false, what);
        println!(
            "INTERFACE | first {what} | {line} {status} | {}",
            state(&host, false)
        );
    }
}

const OTHER_INSTANCE: &str = "i-0fedcba9876543210";

fn on_the_other_host(at: [Option<&'static str>; 2], carried: Option<Vec<u8>>) -> Host {
    let host = Host::new(PAIR, &placed(PAIR, at[0], at[1]), BOOT, false);
    let tag = "sys/devices/virtual/dmi/id/board_asset_tag";
    host.world.fixture.file(tag, &format!("{OTHER_INSTANCE}\n"));
    if let Some(record) = carried {
        let path = mappings_path(&host.world.dir(Owner::B));
        fs::write(&path, record).unwrap();
        let mode = std::os::unix::fs::PermissionsExt::from_mode(0o644);
        fs::set_permissions(&path, mode).unwrap();
    }
    host
}

#[test]
fn leaves_for_another_host_with_or_without_his_directory() {
    let here = left(PAIR, End::RecordStands);
    let record = records(&here)[1].clone();
    let fresh = on_the_other_host([Some(X), Some(Y)], None);
    for b in [false, true] {
        let (line, status, _) = fresh.act(Act::Bind(b));
        assert_eq!(status, 0, "the volume binds on the other host: {line}");
    }
    let stood = records(&here);
    let next = rebooted(&here, PAIR, LATER_BOOT);
    let (line, status, _) = next.act(Act::Unit(false));
    assert_eq!(status, 0, "the first owner here, at the next boot: {line}");
    assert_eq!(
        records(&next)[1],
        stood[1],
        "his record here stands as it was"
    );
    for at in [[Some(X), Some(Y)], [Some(Y), Some(X)], [Some(Z), Some(Y)]] {
        for b in [false, true] {
            for what in FIRST {
                let host = on_the_other_host(at, record.clone());
                let (line, status, writes) = typed_by(&host, b, what);
                println!(
                    "CARRIED | first at {:?}, second at {:?} | {} {what} | {line} {status} | writes {}",
                    at[0],
                    at[1],
                    if b { "second" } else { "first" },
                    writes.len()
                );
            }
        }
    }
}

#[test]
fn a_command_ends_the_record_of_an_owner_who_left_with_his_volume_and_his_interface() {
    let wave = page_of("../../docs/runbooks/failover/RB-wave.md");
    assert!(
        wave.contains("Each `{other_state_dir}` holds no mappings record. A host on which another owner's directory holds one has no crossing by this step"),
        "premise: the host of the owner who stays waits for the end of this record"
    );
    let behind = |interface: bool| {
        let mut layout = placed(WITH_ENIS, Some(X), None);
        layout.retain(|(device, _)| interface || *device != Device::EniOf(true));
        Walk {
            sets: WITH_ENIS,
            records: first_boot(WITH_ENIS),
            layout,
            replaced: false,
            boot: LATER_BOOT,
        }
        .host()
    };
    let (line, status, _) = typed_by(&behind(true), true, "release --detached");
    assert_eq!(
        status, 0,
        "control: his interface is still attached: {line}"
    );
    let ends: Vec<String> = (FIRST.iter())
        .map(|what| {
            let host = behind(false);
            let (line, status, _) = typed_by(&host, true, what);
            format!("{what}: {line} {status}, {}", state(&host, true))
        })
        .collect();
    assert!(
        ends.iter().any(|end| end.ends_with("no record")),
        "each command of his: {}",
        ends.join("; ")
    );
}
