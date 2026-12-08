//! These cases read the guest tables of `scripts/verify-receipts.py` and the guest deadlines of
//! `scripts/rust-lane.sh`, compare the tables with the library's constants and check the deadlines
//! against [`BOUNDS`].

use std::fs;
use std::path::Path;

use kestrike_tools::guest_binder::{
    BOUNDS, CONSOLE_BYTES, EXIT_CODE, LINE_CHARS, Outcome, PASSING, PREFIX, REPORT_BOUND, REPORTS,
};

fn text(relative: &str) -> String {
    fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(relative),
    )
    .unwrap_or_else(|error| panic!("{relative}: {error}"))
}

fn assigned<'a>(source: &'a str, name: &str) -> Result<&'a str, String> {
    let prefix = format!("{name} = ");
    let found: Vec<&str> = source
        .lines()
        .filter_map(|line| line.strip_prefix(&prefix))
        .collect();
    match found.as_slice() {
        [value] => Ok(value),
        other => Err(format!("{name} is assigned {} times", other.len())),
    }
}

fn quoted(value: &str) -> Vec<String> {
    value
        .split('"')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect()
}

fn verifier_holds(source: &str) -> Result<(), String> {
    let expected = [
        ("GUEST_REPORTS", format!("{:?}", REPORTS.to_vec())),
        ("GUEST_PASS", format!("{:?}", [Outcome::Passed.words()])),
        ("PREFIX", format!("{:?}", [PREFIX])),
        ("PASSING", format!("{:?}", [PASSING])),
    ];
    for (name, wanted) in expected {
        let found = format!("{:?}", quoted(assigned(source, name)?));
        if found != wanted {
            return Err(format!("{name} holds {found}, the library {wanted}"));
        }
    }
    let numbers = [
        ("REPORT_BOUND", "256", REPORT_BOUND, 256),
        ("CONSOLE_BYTES", "64 << 20", CONSOLE_BYTES, 64 << 20),
        ("LINE_CHARS", "64 << 10", LINE_CHARS, 64 << 10),
    ];
    for (name, spelled, library, value) in numbers {
        if assigned(source, name)? != spelled || library != value {
            return Err(format!("{name} differs from the library's {library}"));
        }
    }
    let pattern = assigned(source, "GUEST_EXIT_CODE")?;
    let library = EXIT_CODE.as_str();
    let whole = library
        .strip_prefix(r"\A")
        .and_then(|rest| rest.strip_suffix(r"\z"))
        .ok_or_else(|| format!("the library's EXIT_CODE is {library}"))?;
    if pattern != format!("re.compile(r\"{whole}\")") {
        return Err(format!(
            "GUEST_EXIT_CODE is {pattern}, the library {library}"
        ));
    }
    Ok(())
}

#[test]
fn the_verifiers_guest_tables_hold_the_librarys_reports_outcome_and_console_bounds() {
    let source = text("scripts/verify-receipts.py");
    assert_eq!(verifier_holds(&source), Ok(()));
    let planted = source.replacen(
        "\"holder refused\", \"claimed\"",
        "\"holder refused\", \"claim\"",
        1,
    );
    assert_ne!(planted, source);
    assert!(verifier_holds(&planted).is_err());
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
