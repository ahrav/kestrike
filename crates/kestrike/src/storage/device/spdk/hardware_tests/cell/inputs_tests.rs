//! `Inputs::read` stores the value it validated for each variable.

use std::cell::RefCell;
use std::collections::HashMap;

use super::inputs::Inputs;
use super::measure_tests::variables;
use super::owner_tests::Scratch;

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
