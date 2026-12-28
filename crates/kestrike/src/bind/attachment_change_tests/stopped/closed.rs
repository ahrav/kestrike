use super::starts::{Cut, killed, walk};
use super::*;

const ACTS: [Act; 6] = [
    Act::Unit(false),
    Act::Bind(false),
    Act::Release(false),
    Act::Unit(true),
    Act::Bind(true),
    Act::Release(true),
];

fn first_took_the_second_s_old_address() -> Host {
    let host = walk([EBS, EBS], &[(Device::DiskOf(false), Y)], false).host();
    let (line, status, _) = host.act(Act::Unit(false));
    assert_eq!(status, 0, "premise: the first owner binds at Y: {line}");
    host
}

fn detached(host: &Host, b: bool) -> String {
    let others = [host.world.dir(owner(!b))];
    let ended = (host.world.tool(owner(b)))
        .release_expecting(&others, volume(b), true)
        .0;
    ended.map_or_else(
        |error| format!("{error:?}"),
        |released| format!("{released:?}"),
    )
}

fn every_act(built: impl Fn() -> Host) -> Vec<String> {
    let mut lines: Vec<String> = (ACTS.into_iter())
        .map(|act| {
            let (line, status, writes) = built().act(act);
            format!("{act:?}: {line} {status}, {} writes", writes.len())
        })
        .collect();
    for b in [false, true] {
        lines.push(format!("Detached({b}): {}", detached(&built(), b)));
    }
    lines
}

const SKIPPED: &str = "Skipped { bdf: \"0000:00:1e.0\" }";

#[test]
fn a_release_of_a_volume_detached_in_the_boot_ends_beside_another_owner_s_earlier_record_of_its_address()
 {
    let left = || {
        let mut host = first_took_the_second_s_old_address();
        host.world.leave(Y);
        host
    };
    let alone = left();
    fs::remove_file(mappings_path(&alone.world.dir(Owner::B))).unwrap();
    assert_eq!(
        detached(&alone, false),
        SKIPPED,
        "control: no record of the second owner"
    );

    let mut returned = left();
    returned.place(Device::DiskOf(true), Z);
    let (line, status, _) = returned.act(Act::Unit(true));
    assert_eq!(
        status, 0,
        "control: the second owner's volume at a free address: {line}"
    );
    assert_eq!(
        detached(&returned, false),
        SKIPPED,
        "control: behind that bind"
    );

    let lines = every_act(left);
    println!("CLOSED | nothing at Y | {}", lines.join(" | "));
    assert_eq!(detached(&left(), false), SKIPPED, "{}", lines.join("; "));
}

#[test]
fn two_owners_records_of_one_address_have_an_act_where_the_second_owner_s_volume_arrives_there() {
    let lines = every_act(|| {
        let mut host = first_took_the_second_s_old_address();
        host.world.leave(Y);
        host.place(Device::DiskOf(true), Y);
        host
    });
    println!("CLOSED | the second volume at Y | {}", lines.join(" | "));
    let ended = (lines.iter()).any(|line| {
        [" 0, ", "Skipped", "Cleared", "Restored"]
            .iter()
            .any(|end| line.contains(end))
    });
    assert!(ended, "each act refuses: {}", lines.join("; "));
}

#[test]
fn a_volume_that_was_detached_and_attached_again_at_its_address_binds_beside_another_owner_s_earlier_record()
 {
    let back = |at| {
        let mut host = first_took_the_second_s_old_address();
        host.world.leave(Y);
        host.place(Device::DiskOf(false), at);
        host
    };
    let lines = every_act(|| back(Y));
    println!(
        "CLOSED | the first volume back at Y | {}",
        lines.join(" | ")
    );
    let host = back(Y);
    let released = host.act(Act::Release(false));
    let bound = host.act(Act::Bind(false));
    assert_eq!(
        (released.1, bound.1),
        (0, 0),
        "at Y: {released:?} {bound:?}"
    );
    let host = back(Z);
    let released = detached(&host, false);
    let bound = host.act(Act::Bind(false));
    assert_eq!(
        (released.as_str(), bound.1),
        (SKIPPED, 0),
        "at a free address: {bound:?}"
    );
}

#[test]
fn a_release_behind_a_killed_run_restores_beside_another_owner_s_earlier_record_of_the_address() {
    for cut in [
        Cut::Behind("0000:00:1e.0/driver_override=vfio-pci"),
        Cut::Behind("nvme/unbind=0000:00:1e.0"),
    ] {
        let behind = || {
            let host = walk([EBS, EBS], &[(Device::DiskOf(false), Y)], false).host();
            killed(&host, &cut);
            if host.world.driver(Y).is_none() {
                let class = host.world.fixture.host.sys.join("class/nvme");
                fs::remove_dir_all(class.join(&host.world.at[Y])).unwrap();
            }
            host
        };
        let alone = behind();
        fs::remove_file(mappings_path(&alone.world.dir(Owner::B))).unwrap();
        let (line, status, _) = alone.act(Act::Release(false));
        assert_eq!(
            status, 0,
            "control: no record of the second owner, {cut:?}: {line}"
        );
        let host = behind();
        let (line, status, _) = host.act(Act::Release(false));
        assert_eq!(status, 0, "{cut:?}: {line}");
        assert_eq!(host.world.driver(Y).as_deref(), Some("nvme"), "{cut:?}");
    }
}
