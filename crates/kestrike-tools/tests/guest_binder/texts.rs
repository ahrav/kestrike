//! These cases read the guest deadlines of `scripts/rust-lane.sh` and check them against
//! [`BOUNDS`].

use std::fs;
use std::path::Path;

use kestrike_tools::guest_binder::BOUNDS;

fn text(relative: &str) -> String {
    fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(relative),
    )
    .unwrap_or_else(|error| panic!("{relative}: {error}"))
}

fn minutes(lane: &str, name: &str) -> u64 {
    let value = lane
        .lines()
        .filter_map(|line| line.strip_prefix(&format!("{name}=")))
        .collect::<Vec<_>>();
    let [value] = value.as_slice() else {
        panic!("the lane assigns {name} once: {value:?}");
    };
    value.parse().expect("the lane's minutes are digits")
}

fn lane_holds(lane: &str) -> bool {
    let handshake = minutes(lane, "QEMU_HANDSHAKE_MINUTES") * 60;
    let run = minutes(lane, "QEMU_RUN_MINUTES") * 60;
    let within = |name: &str, seconds: u64| {
        BOUNDS.iter().any(|(bounded, low, high)| {
            *bounded == name && (u64::from(*low)..=u64::from(*high)).contains(&seconds)
        })
    };
    within("handshake_seconds", handshake) && within("deadline_seconds", run) && handshake <= run
}

#[test]
fn the_lanes_guest_minutes_lie_within_the_binders_bounds() {
    let lane = text("scripts/rust-lane.sh");
    assert!(lane_holds(&lane));
    let run = minutes(&lane, "QEMU_RUN_MINUTES");
    let longer = lane.replacen(
        &format!("\nQEMU_RUN_MINUTES={run}\n"),
        "\nQEMU_RUN_MINUTES=61\n",
        1,
    );
    assert!(!lane_holds(&longer));
    let handshake = minutes(&lane, "QEMU_HANDSHAKE_MINUTES");
    let later = lane.replacen(
        &format!("\nQEMU_HANDSHAKE_MINUTES={handshake}\n"),
        &format!("\nQEMU_HANDSHAKE_MINUTES={}\n", run + 1),
        1,
    );
    assert!(!lane_holds(&later));
}
