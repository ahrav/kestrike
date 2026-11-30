//! `Inputs::read` stores the value it validated for each variable.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;

use super::inputs::Inputs;
use super::measure::checked;
use super::measure_tests::{WORKLOAD, variables};
use super::owner_tests::Scratch;

fn fifo(path: &Path) {
    let name = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: `name` is a NUL-terminated string that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
}

fn admitted(scratch: &Scratch) -> HashMap<String, String> {
    let mut whole = variables(&scratch.path().join("state"));
    let workload = scratch.path().join("workload.json");
    std::fs::write(&workload, WORKLOAD).unwrap();
    let workload = workload.to_str().unwrap().to_owned();
    whole.insert("KESTRIKE_CELL_WORKLOAD".to_owned(), workload);
    whole
}

fn refusal(whole: &HashMap<String, String>, changes: &[(&str, &str)]) -> Option<String> {
    let mut changed = whole.clone();
    for (name, value) in changes {
        changed.insert(format!("KESTRIKE_CELL_{name}"), (*value).to_owned());
    }
    checked(&|name| changed.get(name).cloned()).err()
}

/// Before state directory creation, `checked` reports which variable points to a FIFO or a file larger than 1 MiB.
#[test]
fn a_special_or_oversized_input_file_is_refused_before_any_effect() {
    let scratch = Scratch::new();
    let whole = admitted(&scratch);
    assert!(refusal(&whole, &[]).is_none());
    let at = |name: &str| scratch.path().join(name).to_str().unwrap().to_owned();
    fifo(Path::new(&at("fifo")));
    let padded = |bytes: usize| format!("{WORKLOAD}{}", " ".repeat(bytes - WORKLOAD.len()));
    std::fs::write(at("long"), padded((1 << 20) + 1)).unwrap();
    std::fs::write(at("full"), padded(1 << 20)).unwrap();
    assert!(refusal(&whole, &[("WORKLOAD", &at("full"))]).is_none());
    for (name, special, long) in [
        (
            "WORKLOAD",
            vec![("WORKLOAD", at("fifo"))],
            vec![("WORKLOAD", at("long"))],
        ),
        (
            "TARGETS",
            vec![("CLASS", "candidate".to_owned()), ("TARGETS", at("fifo"))],
            vec![("CLASS", "candidate".to_owned()), ("TARGETS", at("long"))],
        ),
    ] {
        let changes = |pairs: &[(&'static str, String)]| {
            let pairs: Vec<(&str, &str)> = pairs
                .iter()
                .map(|(name, value)| (*name, value.as_str()))
                .collect();
            refusal(&whole, &pairs)
        };
        let named = Some(format!("KESTRIKE_CELL_{name}"));
        assert_eq!(changes(&special), named);
        assert_eq!(changes(&long), named);
    }
    let targets = [("CLASS", "candidate"), ("TARGETS", &at("workload.json"))];
    assert!(refusal(&whole, &targets).is_none());
    assert!(!scratch.path().join("state").exists());
}

/// `Inputs::read` looks each variable up once. If the provider returns a malformed `KESTRIKE_CELL_DEVICE` or `KESTRIKE_CELL_TARGETS` value on the first lookup, `Inputs::read` returns `Err` with that variable's name.
#[test]
fn each_variable_is_read_once() {
    let scratch = Scratch::new();
    let mut whole = variables(scratch.path());
    whole.insert("KESTRIKE_CELL_CLASS".to_owned(), "candidate".to_owned());
    whole.insert("KESTRIKE_CELL_TARGETS".to_owned(), "/t.json".to_owned());
    let lookups = RefCell::new(HashMap::<String, u32>::new());
    let counted = |name: &str| {
        *lookups.borrow_mut().entry(name.to_owned()).or_default() += 1;
        whole.get(name).cloned()
    };
    let read = Inputs::read(&counted).unwrap();
    assert_eq!(read.device.to_str(), Some("/dev/nvme1n1"));
    assert_eq!(read.targets, Some("/t.json".into()));
    let lookups = lookups.into_inner();
    assert_eq!(lookups.len(), whole.len());
    assert!(lookups.values().all(|&count| count == 1), "{lookups:?}");

    for (name, first) in [
        ("KESTRIKE_CELL_DEVICE", "/dev/../etc/passwd"),
        ("KESTRIKE_CELL_TARGETS", "relative.json"),
    ] {
        let asked = RefCell::new(0);
        let changing = |asked_name: &str| {
            if asked_name != name {
                return whole.get(asked_name).cloned();
            }
            *asked.borrow_mut() += 1;
            match *asked.borrow() {
                1 => Some(first.to_owned()),
                _ => whole.get(asked_name).cloned(),
            }
        };
        assert_eq!(Inputs::read(&changing), Err(name.to_owned()));
    }
}
